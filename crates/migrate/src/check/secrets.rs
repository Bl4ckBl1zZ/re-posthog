//! Do the given keys open the encrypted values? Values stay in memory and are never
//! part of an answer: only table, column, id and the kind of key.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::accounts::ids;
use super::{CheckError, Ctx, answer};
use crate::crypto::{KeyKind, KeyRing, Opened, tokens};
use crate::report::Section;
use crate::schema::Table;
use crate::source::ident;

/// Encrypted columns that PostHog is known to have. Always looked at in full.
const KNOWN_COLUMNS: &[(&str, &str)] = &[
    ("posthog_identityproviderconfig", "oidc_credentials"),
    ("posthog_integration", "sensitive_config"),
    ("posthog_user_integration", "sensitive_config"),
    ("posthog_hogfunction", "encrypted_inputs"),
    ("posthog_hogfunction", "draft_encrypted_inputs"),
    ("posthog_batchexportdestination", "config"),
    ("posthog_externaldatasource", "job_inputs"),
    ("logs_logssigningsecret", "secret"),
    ("llm_analytics_llmproviderkey", "encrypted_config"),
];

/// Rows of each table in which we look for encrypted values of a fork.
const SAMPLE: usize = 20;
/// Values that are opened per column.
const MOST: usize = 2000;

#[derive(Default)]
struct Tally {
    values: i64,
    opened: BTreeMap<KeyKind, i64>,
    nested: i64,
    failed: Vec<String>,
}

impl Tally {
    fn add(&mut self, ring: &KeyRing, id: &str, token: &str) {
        self.values += 1;
        match ring.open(token) {
            Ok(Opened::Decrypted { layers, key, .. }) => {
                *self.opened.entry(key).or_default() += 1;
                self.nested += i64::from(layers > 1);
            }
            Ok(Opened::Plaintext) => {}
            Err(_) => self.failed.push(id.to_owned()),
        }
    }

    fn failures(&self) -> i64 {
        i64::try_from(self.failed.len()).unwrap_or(i64::MAX)
    }
}

pub async fn secrets(ctx: &Ctx<'_>, section: &mut Section) -> Result<(), CheckError> {
    let keys = ctx.config.keys.clone();
    section.fact("SECRET_KEY and fallbacks given", keys.secret_keys.len());
    section.fact(
        "ENCRYPTION_SALT_KEYS given",
        keys.encryption_salt_keys.len(),
    );
    section.fact("SALT_KEY given", keys.salt_keys.len());
    section.fact("FLAGS_SECRET_KEYS given", keys.flags_secret_keys.len());
    // PBKDF2 takes a while.
    let rings = tokio::task::spawn_blocking(move || {
        (KeyRing::fields(&keys), KeyRing::flag_payloads(&keys))
    });
    let Ok((fields, flags)) = rings.await else {
        section.unanswered("keys", &"cannot derive the keys");
        return Ok(());
    };

    let mut columns: BTreeMap<(String, String), bool> = BTreeMap::new();
    for (table, column) in KNOWN_COLUMNS {
        if ctx.schema.has(table, column) {
            columns.insert(((*table).into(), (*column).into()), true);
        }
    }
    let found = find_columns(ctx, section).await?;
    for column in found {
        columns.entry(column).or_insert(false);
    }
    let mut rows = Vec::new();
    for ((table, column), known) in &columns {
        let question = format!("{table}.{column}");
        let result = open_column(ctx, &fields, table, column).await;
        let Some((tally, cut)) = answer(section, &question, result)? else {
            continue;
        };
        if tally.values == 0 {
            continue;
        }
        let reason = "holds encrypted values and is not on our list; a fork can have added it";
        section.warn("secrets", &question, reason, i64::from(!known));
        let reason = "values that no given key opens. What needs them must be set up again";
        section.warn("secrets", &question, reason, tally.failures());
        if !tally.failed.is_empty() {
            section.fact(
                format!("{question}, ids that do not open"),
                ids(&tally.failed),
            );
        }
        report(section, &mut rows, &question, &tally, cut);
    }
    flag_payloads(ctx, section, &flags, &mut rows).await?;
    let columns = [
        "column",
        "values",
        "opened",
        "with which keys",
        "in two layers",
        "not opened",
    ];
    section.table("Encrypted values", &columns, rows);
    Ok(())
}

fn report(
    section: &mut Section,
    rows: &mut Vec<Vec<Value>>,
    question: &str,
    tally: &Tally,
    cut: bool,
) {
    let public = tally.opened.get(&KeyKind::PublicDefault).copied();
    let reason = "values encrypted with the public default key: treat them as known to others \
                  and change them";
    section.warn("secrets", question, reason, public.unwrap_or(0));
    let kinds = tally
        .opened
        .iter()
        .map(|(kind, count)| format!("{kind}: {count}"));
    let values = if cut {
        json!(format!("first {}", tally.values))
    } else {
        json!(tally.values)
    };
    rows.push(vec![
        json!(question),
        values,
        json!(tally.opened.values().sum::<i64>()),
        json!(kinds.collect::<Vec<_>>().join("; ")),
        json!(tally.nested),
        json!(tally.failures()),
    ]);
}

fn may_hold_text(kind: &str) -> bool {
    kind.starts_with("character varying") || matches!(kind, "text" | "json" | "jsonb")
}

/// Looks for the start of a token in a few rows of every table.
async fn find_columns(
    ctx: &Ctx<'_>,
    section: &mut Section,
) -> Result<Vec<(String, String)>, CheckError> {
    let mut found = Vec::new();
    let mut names: Vec<&String> = ctx.schema.main.tables.keys().collect();
    if ctx.schema.persons_apart {
        let more = ctx.schema.persons.tables.keys();
        names.extend(more.filter(|name| !ctx.schema.main.tables.contains_key(*name)));
    }
    let mut refused = 0;
    for name in names {
        let database = if ctx.schema.main.tables.contains_key(name) {
            &ctx.source.postgres
        } else {
            &ctx.source.persons
        };
        let tables = [&ctx.schema.main.tables, &ctx.schema.persons.tables];
        let Some(table) = tables.iter().find_map(|tables| tables.get(name)) else {
            continue;
        };
        // Views can be expensive, and show rows of tables that we see anyway.
        if !matches!(table.relkind.as_str(), "r" | "p") {
            continue;
        }
        let text: Vec<&String> = table
            .columns
            .iter()
            .filter(|(_, column)| may_hold_text(&column.kind))
            .map(|(name, _)| name)
            .collect();
        if text.is_empty() {
            continue;
        }
        let tests = text.iter().map(|column| {
            format!(
                "coalesce(bool_or(position('gAAAAA' in {}::text) > 0), false)",
                ident(column)
            )
        });
        let tests = tests.collect::<Vec<_>>().join(", ");
        let list = text
            .iter()
            .map(|column| ident(column))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT ARRAY[{tests}] FROM (SELECT {list} FROM {} LIMIT {SAMPLE}) t",
            ident(name)
        );
        match database
            .query(sql)
            .time(super::COUNT_TIME)
            .scalar::<Vec<bool>>()
            .await
        {
            Ok(hits) => {
                let hits = text.iter().zip(hits).filter(|(_, hit)| *hit);
                // Flag payloads have their own scheme and are read below.
                found.extend(
                    hits.map(|(column, _)| (name.clone(), (*column).clone()))
                        .filter(|(table, _)| table != "posthog_featureflag"),
                );
            }
            Err(error) if error.is_fatal() => return Err(error.into()),
            Err(_) => refused += 1,
        }
    }
    let reason = "tables that this login may not read, so encrypted values in them are not known";
    section.warn("secrets", "", reason, refused);
    Ok(found)
}

/// SQL that gives the primary key of a row as text.
fn row_id(table: &Table) -> String {
    if table.primary_key.is_empty() {
        return "ctid::text".into();
    }
    let parts = table
        .primary_key
        .iter()
        .map(|name| format!("{}::text", ident(name)));
    format!("concat_ws('/', {})", parts.collect::<Vec<_>>().join(", "))
}

async fn open_column(
    ctx: &Ctx<'_>,
    ring: &KeyRing,
    table: &str,
    column: &str,
) -> Result<(Tally, bool), CheckError> {
    let mut tally = Tally::default();
    let Some(shape) = ctx.schema.postgres(table) else {
        return Ok((tally, false));
    };
    let sql = format!(
        "SELECT {}, {column}::text FROM {} WHERE {column}::text LIKE '%gAAAAA%' LIMIT {MOST}",
        row_id(shape),
        ident(table),
        column = ident(column),
    );
    let rows: Vec<(String, String)> = ctx.pg(table, sql).all().await?;
    for (id, text) in &rows {
        // One token, or JSON with tokens as leaves.
        let value = serde_json::from_str(text).unwrap_or_else(|_| Value::from(text.as_str()));
        for token in tokens(&value) {
            tally.add(ring, id, token);
        }
    }
    Ok((tally, rows.len() == MOST))
}

async fn flag_payloads(
    ctx: &Ctx<'_>,
    section: &mut Section,
    ring: &KeyRing,
    rows: &mut Vec<Vec<Value>>,
) -> Result<(), CheckError> {
    const TABLE: &str = "posthog_featureflag";
    const ITEM: &str = "posthog_featureflag.filters.payloads";
    if !ctx.schema.has(TABLE, "has_encrypted_payloads") {
        return Ok(());
    }
    let sql = format!(
        "SELECT id::text, coalesce(filters->'payloads', 'null') FROM {TABLE} \
         WHERE has_encrypted_payloads AND NOT coalesce(deleted, false) ORDER BY id LIMIT 10000"
    );
    let flags: Vec<(String, Value)> = ctx.pg(TABLE, sql).all().await?;
    let mut tally = Tally::default();
    let (mut plain, mut placeholder, mut odd) = (0, 0, 0);
    for (id, payloads) in &flags {
        let payloads = payloads
            .as_object()
            .into_iter()
            .flat_map(|map| map.values());
        for payload in payloads {
            let Some(text) = payload.as_str() else {
                plain += 1;
                continue;
            };
            if text.starts_with("*****") {
                placeholder += 1;
                continue;
            }
            match ring.open(text) {
                Ok(Opened::Plaintext) => plain += 1,
                opened => {
                    if let Ok(Opened::Decrypted { plain, .. }) = opened {
                        odd += i64::from(serde_json::from_str::<Value>(plain.expose()).is_err());
                    }
                    tally.add(ring, id, text);
                }
            }
        }
    }
    let reason =
        "encrypted flag payloads that no given key opens. Apps would lose this configuration";
    section.block("secrets", ITEM, reason, tally.failures());
    if !tally.failed.is_empty() {
        section.fact("flags whose payload does not open", ids(&tally.failed));
    }
    let reason = "payloads of encrypted flags are stored in plain text";
    section.warn("secrets", ITEM, reason, plain);
    let reason = "payloads were overwritten with the placeholder for hidden values and are lost";
    section.warn("secrets", ITEM, reason, placeholder);
    section.warn(
        "secrets",
        ITEM,
        "decrypted payloads are not valid JSON",
        odd,
    );
    if tally.values > 0 {
        report(section, rows, ITEM, &tally, false);
    }
    Ok(())
}
