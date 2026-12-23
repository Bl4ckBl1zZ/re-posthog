//! Do the given keys open the encrypted values? Values stay in memory and are never
//! part of an answer: only table, column, id and the kind of key.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::accounts::ids;
use super::{CheckError, Ctx, answer, row_id};
use crate::crypto::{KeyKind, KeyRing, OpenError, Opened, tokens, unlike_tokens};
use crate::report::{Found, Section};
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
const MOST: usize = 5000;
const MOST_FLAGS: usize = 10_000;

#[derive(Default)]
struct Tally {
    values: i64,
    opened: BTreeMap<KeyKind, i64>,
    nested: i64,
    /// Rows with values that no key opens.
    failed: Vec<String>,
    /// Rows with values that are not whole.
    damaged: Vec<String>,
    /// Rows with long values that do not even start like an encrypted one.
    unlike: Vec<String>,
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
            Err(OpenError::NoKey) => self.failed.push(id.to_owned()),
            Err(OpenError::Damaged) => self.damaged.push(id.to_owned()),
        }
    }

    fn failures(&self) -> usize {
        self.failed.len() + self.damaged.len() + self.unlike.len()
    }

    /// Why values do not open. If the keys open others of the same column, they are the
    /// right ones.
    fn reasons(&self) -> [(&'static str, &Vec<String>); 3] {
        let no_key = if self.opened.is_empty() {
            "values that no given key opens. What needs them must be set up again, or give the \
             right key"
        } else {
            "values that no given key opens, while others of the same column do open. They are \
             damaged, or a former key is missing"
        };
        let damaged = "encrypted values that are not whole, such as cut ones. They are lost at \
                       the source too";
        let unlike = "long values that do not start like encrypted ones: plain text, or damaged \
                      at their start. Look at these rows";
        [
            (no_key, &self.failed),
            (damaged, &self.damaged),
            (unlike, &self.unlike),
        ]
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
    for key in fields.unusable() {
        let reason = "cannot be used: it must have exactly 32 characters. What it has encrypted \
                      does not open";
        section.warn("secrets", &key.to_string(), reason, 1);
    }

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
        let result = open_column(ctx, &fields, table, column, *known).await;
        let Some((tally, cut)) = answer(section, &question, result)? else {
            continue;
        };
        if cut {
            let problem = format!("only the first {MOST} rows with encrypted values were opened");
            section.unanswered(&question, &problem);
        }
        if tally.values == 0 {
            continue;
        }
        let reason = "holds encrypted values and is not on our list; a fork can have added it";
        section.warn("secrets", &question, reason, i64::from(!known));
        for (reason, list) in tally.reasons() {
            section.warn("secrets", &question, reason, Found::of(list));
        }
        if tally.failures() > 0 {
            section.fact(
                format!("{question}, ids that do not open"),
                ids(tally.reasons().into_iter().flat_map(|(_, ids)| ids)),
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
    section.fact(
        "rows of each table in which other columns with encrypted values are looked for",
        SAMPLE,
    );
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
            .time(ctx.config.limits.count_time)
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
            Err(error) => section.unanswered(&format!("encrypted values in {name}"), &error),
        }
    }
    Ok(found)
}

async fn open_column(
    ctx: &Ctx<'_>,
    ring: &KeyRing,
    table: &str,
    column: &str,
    known: bool,
) -> Result<(Tally, bool), CheckError> {
    let mut tally = Tally::default();
    let Some(shape) = ctx.schema.postgres(table) else {
        return Ok((tally, false));
    };
    // Where encrypted values belong, also those that have lost their start.
    let unlike = if known {
        format!("OR {}::text ~ '[A-Za-z0-9_=-]{{100}}'", ident(column))
    } else {
        String::new()
    };
    let sql = format!(
        "SELECT {}, {column}::text FROM {} WHERE {column}::text LIKE '%gAAAAA%' {unlike} \
         LIMIT {MOST}",
        row_id(shape),
        ident(table),
        column = ident(column),
    );
    let rows: Vec<(String, String)> = ctx.pg(table, sql).all().await?;
    for (id, text) in &rows {
        // One token, or JSON with tokens as leaves.
        let value = serde_json::from_str(text).unwrap_or_else(|_| Value::from(text.as_str()));
        let tokens = tokens(&value);
        if known && !unlike_tokens(&value).is_empty() {
            tally.values += 1;
            tally.unlike.push(id.clone());
        } else if tokens.is_empty() && known {
            // Something of a token is in there, but not where it belongs.
            tally.values += 1;
            tally.damaged.push(id.clone());
        }
        for token in tokens {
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
        "SELECT id::text, coalesce((filters->'payloads')::text, 'null') FROM {TABLE} \
         WHERE has_encrypted_payloads AND NOT coalesce(deleted, false) ORDER BY id LIMIT {MOST_FLAGS}"
    );
    let flags: Vec<(String, String)> = ctx.pg(TABLE, sql).all().await?;
    section.whole_list("flags with encrypted payloads", &flags, MOST_FLAGS);
    let mut tally = Tally::default();
    let (mut plain, mut placeholder, mut odd) = (Vec::new(), Vec::new(), Vec::new());
    let mut unreadable = Vec::new();
    for (id, payloads) in &flags {
        let Ok(payloads) = serde_json::from_str::<Value>(payloads) else {
            unreadable.push(id);
            continue;
        };
        let payloads = payloads
            .as_object()
            .into_iter()
            .flat_map(|map| map.values());
        for payload in payloads {
            let Some(text) = payload.as_str() else {
                plain.push(id);
                continue;
            };
            if text.starts_with("*****") {
                placeholder.push(id);
                continue;
            }
            match ring.open(text) {
                Ok(Opened::Plaintext) => plain.push(id),
                opened => {
                    if let Ok(Opened::Decrypted { plain, .. }) = opened
                        && serde_json::from_str::<Value>(plain.expose()).is_err()
                    {
                        odd.push(id);
                    }
                    tally.add(ring, id, text);
                }
            }
        }
    }
    let reason = "encrypted flag payloads that no given key opens. Apps would lose this configuration. \
         Give every key that the source has ever used";
    section.block("secrets", ITEM, reason, Found::of(&tally.failed));
    let reason = "encrypted flag payloads that are not whole. The source cannot read them either";
    section.warn("secrets", ITEM, reason, Found::of(&tally.damaged));
    if tally.failures() > 0 {
        let list = tally.failed.iter().chain(&tally.damaged);
        section.fact("flags whose payload does not open", ids(list));
    }
    let reason = "payloads of flags are JSON that this program cannot read, so nobody knows \
                  whether the keys open them. Save these flags again at the source";
    section.block("secrets", ITEM, reason, Found::of(unreadable));
    let reason = "payloads of encrypted flags are stored in plain text";
    section.warn("secrets", ITEM, reason, Found::of(plain));
    let reason = "payloads were overwritten with the placeholder for hidden values and are lost";
    section.warn("secrets", ITEM, reason, Found::of(placeholder));
    section.warn(
        "secrets",
        ITEM,
        "decrypted payloads are not valid JSON",
        Found::of(odd),
    );
    if tally.values > 0 {
        report(section, rows, ITEM, &tally, false);
    }
    Ok(())
}
