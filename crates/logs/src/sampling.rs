//! Rules that leave out logs and spans before they are stored. They work as in PostHog's
//! `nodejs/src/logs/sampling`, so that both sides keep the same while a project moves.
//!
//! A part is chosen by the hash of the trace, so a trace is kept whole. Without a trace it
//! is the hash of the id of the row.

use std::collections::{BTreeMap, HashMap};

use app_core::ids::TeamId;
use app_core::patterns::{self, Budget, LeftOut, MAX_STORED, Pattern};
use chrono::{DateTime, Utc};
use futures::TryStreamExt as _;
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

pub const MAX_DEPTH: usize = 16;
pub const MAX_NODES: usize = 256;
const PATHS: [&str; 4] = ["url.path", "http.path", "http.route", "path"];

type Attributes = BTreeMap<String, String>;

/// What rules look at.
pub struct Subject<'a> {
    pub id: Uuid,
    pub service: &'a str,
    /// Of a log.
    pub level: Option<&'a str>,
    pub body: Option<&'a str>,
    /// Name, kind and status of a span.
    pub span: Option<(&'a str, i32, i32)>,
    pub trace: &'a [u8],
    pub attributes: &'a Attributes,
    pub resource: &'a Attributes,
    pub bytes: usize,
}

#[derive(Debug, sqlx::FromRow)]
pub struct Stored {
    pub id: Uuid,
    pub rule_type: String,
    pub scope_service: Option<String>,
    pub scope_path_pattern: Option<String>,
    pub config: Value,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Keep,
    Drop,
    Sample(f64),
}

#[derive(Debug)]
enum Kind {
    /// For debug, info, warn and error.
    Severity([Action; 4]),
    Drop {
        patterns: Vec<Pattern>,
        attribute: Option<String>,
        filter: Option<Node>,
    },
    Limit {
        per_second: f64,
        burst: f64,
        by_bytes: bool,
        filter: Option<Node>,
    },
}

#[derive(Debug)]
enum Predicate {
    Exists,
    Is(String),
    IsNot(String),
}

#[derive(Debug)]
struct Rule {
    id: Uuid,
    service: Option<String>,
    path: Option<Pattern>,
    keep_status: Option<f64>,
    keep_latency: Option<f64>,
    keep: Vec<(String, Predicate)>,
    kind: Kind,
}

/// The rules of a project for one kind of data.
#[derive(Debug, Default)]
pub struct Rules(Vec<Rule>);

#[derive(Debug, Clone, Default)]
pub struct Buckets {
    /// What is left of each limit, and when that was.
    left: HashMap<Uuid, (f64, DateTime<Utc>)>,
    /// How many each rule has left out since [`Buckets::take_dropped`].
    dropped: HashMap<Uuid, i64>,
}

impl Buckets {
    fn drop_for(&mut self, rule: &Rule) -> bool {
        *self.dropped.entry(rule.id).or_default() += 1;
        false
    }

    pub fn take_dropped(&mut self) -> HashMap<Uuid, i64> {
        std::mem::take(&mut self.dropped)
    }
}

/// Adds to the numbers that the list of rules shows. They are kept for two days.
pub async fn count_dropped(postgres: &PgPool, dropped: HashMap<Uuid, i64>) -> sqlx::Result<()> {
    if dropped.is_empty() {
        return Ok(());
    }
    let (rules, counts): (Vec<Uuid>, Vec<i64>) = dropped.into_iter().unzip();
    sqlx::query(
        "INSERT INTO logs_rule_drops (team_id, rule_id, hour, count) \
         SELECT rule.team_id, rule.id, date_trunc('hour', now()), one.count \
         FROM unnest($1::uuid[], $2::bigint[]) AS one (id, count) \
         JOIN logs_sampling_rules rule ON rule.id = one.id \
         ON CONFLICT (rule_id, hour) DO UPDATE SET count = logs_rule_drops.count + EXCLUDED.count",
    )
    .bind(&rules)
    .bind(&counts)
    .execute(postgres)
    .await?;
    sqlx::query(
        "DELETE FROM logs_rule_drops WHERE rule_id = ANY($1) AND hour < now() - interval '2 days'",
    )
    .bind(&rules)
    .execute(postgres)
    .await?;
    Ok(())
}

/// The rules of a project that are on.
#[derive(Debug, Default)]
pub struct Loaded {
    pub logs: Rules,
    pub spans: Rules,
    left_out: Vec<(Uuid, LeftOut)>,
    budget: Budget,
}

impl Loaded {
    /// About how much memory they take.
    pub fn bytes(&self) -> usize {
        self.budget.used()
    }
}

/// Rules that cannot be read, or for which there is no memory, are left out, with all that
/// come after them: they could have kept what those drop. So too much is stored, not too little.
pub async fn load(postgres: &PgPool, team: TeamId) -> sqlx::Result<Loaded> {
    let loaded = read(postgres, team, None).await?;
    patterns::warn_left_out("logs and spans", team, loaded.left_out.len());
    Ok(loaded)
}

/// Rules that are on and do nothing.
pub async fn left_out(postgres: &PgPool, team: TeamId) -> sqlx::Result<Vec<(Uuid, LeftOut)>> {
    let _one = patterns::one_at_a_time().await;
    Ok(read(postgres, team, None).await?.left_out)
}

/// Checks a rule, and if it is on, together with the others. The error is for who has
/// written it.
pub async fn check(
    postgres: &PgPool,
    team: TeamId,
    rule: &Stored,
    enabled: bool,
) -> sqlx::Result<Result<(), String>> {
    let _one = patterns::one_at_a_time().await;
    let mut others = Loaded::default();
    if enabled {
        others = read(postgres, team, Some(rule.id)).await?;
    }
    Ok(compile(rule, &mut others.budget).map(|_| ()))
}

async fn read(postgres: &PgPool, team: TeamId, without: Option<Uuid>) -> sqlx::Result<Loaded> {
    // A config that is too large becomes null, which is no rule.
    let mut rows = sqlx::query_as::<_, Stored>(
        "SELECT id, rule_type, scope_service, scope_path_pattern, source, \
         CASE WHEN octet_length(config::text) <= $2 THEN config ELSE 'null' END AS config \
         FROM logs_sampling_rules \
         WHERE team_id = $1 AND enabled AND id IS DISTINCT FROM $3 \
         ORDER BY priority, created_at, id",
    )
    .bind(team)
    .bind(MAX_STORED)
    .bind(without)
    // One by one, as all together can be large.
    .fetch(postgres);
    let mut loaded = Loaded::default();
    let (mut end_of_logs, mut end_of_spans) = (false, false);
    while let Some(row) = rows.try_next().await? {
        let (rules, is_end) = match row.source.as_str() {
            "spans" => (&mut loaded.spans.0, &mut end_of_spans),
            _ => (&mut loaded.logs.0, &mut end_of_logs),
        };
        if *is_end {
            loaded.left_out.push((row.id, LeftOut::After));
            continue;
        }
        match compile(&row, &mut loaded.budget) {
            Ok(rule) => rules.push(rule),
            Err(_) => {
                *is_end = true;
                loaded.left_out.push((row.id, loaded.budget.why()));
            }
        }
    }
    Ok(loaded)
}

fn compile(row: &Stored, budget: &mut Budget) -> Result<Rule, String> {
    let config = &row.config;
    let texts = [&row.scope_service, &row.scope_path_pattern].into_iter();
    let texts: usize = texts.flatten().map(String::len).sum();
    budget.rule(config.to_string().len() + texts)?;
    if !config.is_object() {
        return Err("config must be an object.".into());
    }
    let filter = |budget: &mut Budget| Node::read(&config["filter_group"], budget);
    let kind = match row.rule_type.as_str() {
        "severity_sampling" => {
            let actions = ["DEBUG", "INFO", "WARN", "ERROR"].map(|level| {
                let action = &config["actions"][level];
                match action["type"].as_str() {
                    Some("drop") => Action::Drop,
                    Some("sample") => action["rate"]
                        .as_f64()
                        .map_or(Action::Keep, |rate| Action::Sample(rate.clamp(0.0, 1.0))),
                    _ => Action::Keep,
                }
            });
            Kind::Severity(actions)
        }
        "path_drop" => {
            let patterns = config["patterns"].as_array().into_iter().flatten();
            let patterns = patterns.map(|text| {
                let text = text.as_str().ok_or("Each pattern must be a string.")?;
                budget.pattern(text, false)
            });
            let attribute = config["match_attribute_key"].as_str();
            let patterns = patterns.collect::<Result<_, String>>()?;
            Kind::Drop {
                patterns,
                attribute: attribute.filter(|key| !key.is_empty()).map(str::to_owned),
                filter: filter(budget)?,
            }
        }
        "rate_limit" => {
            let by_bytes = !config["kb_per_second"].is_null();
            let (rate, burst) = if by_bytes {
                if !config["logs_per_second"].is_null() {
                    let text = "Set either `logs_per_second` or `kb_per_second`, not both.";
                    return Err(text.into());
                }
                (&config["kb_per_second"], &config["burst_kb"])
            } else {
                (&config["logs_per_second"], &config["burst_logs"])
            };
            let rate = rate.as_f64().map(f64::floor);
            let rate = rate.filter(|rate| (1.0..=1e6).contains(rate));
            let rate = rate.ok_or("The limit must be from 1 to 1000000 per second.")?;
            let burst = match burst.as_f64() {
                None => rate * 3.0,
                Some(burst) if burst >= rate => burst.floor(),
                Some(_) => return Err("The burst must not be smaller than the limit.".into()),
            };
            let unit = if by_bytes { 1000.0 } else { 1.0 };
            Kind::Limit {
                per_second: rate * unit,
                burst: burst.min(1e7) * unit,
                by_bytes,
                filter: filter(budget)?,
            }
        }
        _ => return Err("There is no such kind of rule.".into()),
    };
    let always = &config["always_keep"];
    let predicates = always["attribute_predicates"].as_array();
    let predicates = predicates.into_iter().flatten();
    let keep = predicates.filter_map(|one| {
        let value = || one["value"].as_str().map(str::to_owned);
        let predicate = match one["op"].as_str()? {
            "exists" => Predicate::Exists,
            "eq" => Predicate::Is(value()?),
            "ne" => Predicate::IsNot(value()?),
            _ => return None,
        };
        Some((one["key"].as_str()?.to_owned(), predicate))
    });
    let path = row.scope_path_pattern.as_deref();
    let path = path.filter(|text| !text.is_empty());
    let service = row.scope_service.clone();
    Ok(Rule {
        id: row.id,
        service: service.filter(|name| !name.is_empty()),
        path: path.map(|text| budget.pattern(text, false)).transpose()?,
        keep_status: always["status_gte"].as_f64(),
        keep_latency: always["latency_ms_gt"].as_f64(),
        keep: keep.collect(),
        kind,
    })
}

impl Subject<'_> {
    fn path(&self) -> &str {
        let mut found = PATHS.iter().filter_map(|key| self.attributes.get(*key));
        found
            .find(|path| !path.is_empty())
            .map_or("", String::as_str)
    }

    fn number(&self, keys: [&str; 2]) -> Option<f64> {
        let mut found = keys.iter().filter_map(|key| self.attributes.get(*key));
        found.find(|text| !text.is_empty())?.trim().parse().ok()
    }

    /// From 0 to 1.
    fn hash(&self) -> f64 {
        let hash = if self.trace.iter().all(|byte| *byte == 0) {
            Sha256::digest(self.id.as_bytes())
        } else {
            Sha256::digest(self.trace)
        };
        let number = hash
            .iter()
            .take(4)
            .fold(0_u32, |sum, byte| sum << 8 | u32::from(*byte));
        f64::from(number) / f64::from(u32::MAX)
    }

    fn severity(&self) -> usize {
        match self.level {
            Some("trace" | "debug") => 0,
            Some("warn") => 2,
            Some("error" | "fatal") => 3,
            _ => 1,
        }
    }

    fn value(&self, kind: &str, key: &str) -> Option<String> {
        let text = |value: &str| Some(value.to_owned());
        if matches!(key, "service_name" | "service.name") {
            return text(self.service);
        }
        let is_level = matches!(key, "severity_text" | "level" | "severity_level");
        if let Some(level) = self.level.filter(|_| is_level) {
            return text(level);
        }
        if key == "message" || kind == "log" {
            return self.body.and_then(text);
        }
        if let (Some((name, span_kind, status)), "span_attribute" | "span") = (self.span, kind) {
            match key {
                "name" => return text(name),
                "kind" => return Some(span_kind.to_string()),
                "status_code" => return Some(status.to_string()),
                _ => {}
            }
        }
        let found = match kind {
            "log_attribute" | "span_attribute" => self.attributes.get(key),
            "log_resource_attribute" | "span_resource_attribute" => self.resource.get(key),
            _ => self.attributes.get(key).or_else(|| self.resource.get(key)),
        };
        found.cloned()
    }
}

impl Rule {
    fn is_for(&self, subject: &Subject<'_>) -> bool {
        self.service
            .as_ref()
            .is_none_or(|service| service == subject.service)
            && self
                .path
                .as_ref()
                .is_none_or(|path| path.is_match(subject.path()))
    }

    fn always_keeps(&self, subject: &Subject<'_>) -> bool {
        let status = || subject.number(["http.status_code", "http.response.status_code"]);
        let latency = || subject.number(["http.server.duration_ms", "duration_ms"]);
        self.keep_status
            .is_some_and(|least| status().is_some_and(|status| status >= least))
            || self
                .keep_latency
                .is_some_and(|least| latency().is_some_and(|latency| latency > least))
            || self.keep.iter().any(|(key, predicate)| {
                let value = subject.attributes.get(key);
                match predicate {
                    Predicate::Exists => value.is_some(),
                    Predicate::Is(other) => value == Some(other),
                    Predicate::IsNot(other) => value.is_some_and(|value| value != other),
                }
            })
    }
}

impl Rules {
    /// Whether it is stored. A limit counts only what no other rule has decided.
    pub fn keeps(&self, subject: &Subject<'_>, now: DateTime<Utc>, buckets: &mut Buckets) -> bool {
        let mut limit = None;
        for rule in self.0.iter().filter(|rule| rule.is_for(subject)) {
            if rule.always_keeps(subject) {
                return true;
            }
            match &rule.kind {
                Kind::Severity(actions) => {
                    return match actions[subject.severity()] {
                        Action::Keep => true,
                        Action::Drop => buckets.drop_for(rule),
                        Action::Sample(rate) => subject.hash() < rate || buckets.drop_for(rule),
                    };
                }
                Kind::Drop {
                    patterns,
                    attribute,
                    filter,
                } => {
                    let text = match attribute {
                        Some(key) => subject.attributes.get(key).map_or("", String::as_str),
                        None => subject.path(),
                    };
                    let fits = |node: &Node| node.fits(subject);
                    if patterns.iter().any(|pattern| pattern.is_match(text))
                        || filter.as_ref().is_some_and(fits)
                    {
                        return buckets.drop_for(rule);
                    }
                }
                Kind::Limit { filter, .. } => {
                    if filter.as_ref().is_none_or(|node| node.fits(subject)) {
                        limit = limit.or(Some(rule));
                    }
                }
            }
        }
        let Some(rule) = limit else {
            return true;
        };
        let Kind::Limit {
            per_second,
            burst,
            by_bytes,
            ..
        } = rule.kind
        else {
            return true;
        };
        #[allow(clippy::cast_precision_loss)]
        let cost = if by_bytes { subject.bytes as f64 } else { 1.0 };
        let (left, since) = buckets.left.entry(rule.id).or_insert((burst, now));
        #[allow(clippy::cast_precision_loss)]
        let passed = (now - *since).num_milliseconds().max(0) as f64 / 1000.0;
        *left = (*left + passed * per_second).min(burst);
        *since = now.max(*since);
        let fits = *left >= cost;
        if fits {
            *left -= cost;
        }
        fits || buckets.drop_for(rule)
    }
}

/// A group of filters, or one.
#[derive(Debug)]
enum Node {
    Group { is_or: bool, parts: Vec<Node> },
    Leaf(Leaf),
}

#[derive(Debug)]
struct Leaf {
    key: String,
    kind: String,
    operator: String,
    values: Vec<String>,
    pattern: Option<Pattern>,
}

impl Node {
    fn read(group: &Value, budget: &mut Budget) -> Result<Option<Self>, String> {
        if group.is_null() {
            return Ok(None);
        }
        let mut left = MAX_NODES;
        Self::part(group, 0, &mut left, budget).map(Some)
    }

    fn part(
        value: &Value,
        depth: usize,
        left: &mut usize,
        budget: &mut Budget,
    ) -> Result<Self, String> {
        *left = left
            .checked_sub(1)
            .ok_or_else(|| format!("filter_group has more than {MAX_NODES} parts."))?;
        if depth >= MAX_DEPTH {
            return Err(format!("filter_group is nested deeper than {MAX_DEPTH}."));
        }
        if let Some(values) = value["values"].as_array() {
            if values.is_empty() {
                let text = "Every group in filter_group must contain at least one filter.";
                return Err(text.into());
            }
            let parts = values
                .iter()
                .map(|one| Self::part(one, depth + 1, left, budget));
            return Ok(Self::Group {
                is_or: value["type"] == "OR",
                parts: parts.collect::<Result<_, _>>()?,
            });
        }
        let text = |value: &Value| match value {
            Value::Null => None,
            Value::String(text) => Some(text.clone()),
            value => Some(value.to_string()),
        };
        let key = value["key"].as_str().filter(|key| !key.is_empty());
        let key = key.ok_or("Each filter in filter_group needs a key.")?;
        let values: Vec<String> = match &value["value"] {
            Value::Array(values) => values.iter().filter_map(text).collect(),
            value => text(value).into_iter().collect(),
        };
        let operator = value["operator"].as_str().unwrap_or("exact");
        let regex = operator.ends_with("regex").then(|| {
            let first = values.first().map_or("", String::as_str);
            budget.pattern(first, true)
        });
        Ok(Self::Leaf(Leaf {
            key: key.to_owned(),
            kind: value["type"].as_str().unwrap_or_default().to_owned(),
            operator: operator.to_owned(),
            values,
            pattern: regex.transpose()?,
        }))
    }

    fn fits(&self, subject: &Subject<'_>) -> bool {
        match self {
            Self::Group { is_or: true, parts } => parts.iter().any(|part| part.fits(subject)),
            Self::Group { parts, .. } => parts.iter().all(|part| part.fits(subject)),
            Self::Leaf(leaf) => leaf.fits(subject.value(&leaf.kind, &leaf.key).as_deref()),
        }
    }
}

impl Leaf {
    /// Something that is missing fits no filter but `is_not_set`, unlike in searches.
    fn fits(&self, value: Option<&str>) -> bool {
        match self.operator.as_str() {
            "is_set" => return value.is_some_and(|value| !value.is_empty()),
            "is_not_set" => return value.is_none_or(str::is_empty),
            _ => {}
        }
        let (Some(value), false) = (value, self.values.is_empty()) else {
            return false;
        };
        let lower = value.to_lowercase();
        let any = |fits: &dyn Fn(&str) -> bool| {
            let mut values = self.values.iter().map(|one| one.to_lowercase());
            values.any(|one| fits(&one))
        };
        let compare = |fits: &dyn Fn(f64, f64) -> bool| {
            let numbers = (value.trim().parse(), self.values[0].trim().parse());
            matches!(numbers, (Ok(left), Ok(right)) if fits(left, right))
        };
        match self.operator.as_str() {
            "exact" | "in" => any(&|one| one == lower),
            "is_not" | "not_in" => !any(&|one| one == lower),
            "icontains" => any(&|one| lower.contains(one)),
            "not_icontains" => !any(&|one| lower.contains(one)),
            "starts_with" => any(&|one| lower.starts_with(one)),
            "not_starts_with" => !any(&|one| lower.starts_with(one)),
            "ends_with" => any(&|one| lower.ends_with(one)),
            "not_ends_with" => !any(&|one| lower.ends_with(one)),
            "regex" => self.pattern.as_ref().is_some_and(|one| one.is_match(value)),
            "not_regex" => self
                .pattern
                .as_ref()
                .is_some_and(|one| !one.is_match(value)),
            "gt" => compare(&|left, right| left > right),
            "gte" => compare(&|left, right| left >= right),
            "lt" => compare(&|left, right| left < right),
            "lte" => compare(&|left, right| left <= right),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeDelta;
    use serde_json::json;

    use super::*;

    fn stored(rule_type: &str, config: Value) -> Stored {
        Stored {
            id: Uuid::new_v4(),
            rule_type: rule_type.into(),
            scope_service: None,
            scope_path_pattern: None,
            config,
            source: "logs".into(),
        }
    }

    fn rules(list: &[Stored]) -> Rules {
        let mut budget = Budget::default();
        let rules = list.iter().map(|rule| compile(rule, &mut budget).unwrap());
        Rules(rules.collect())
    }

    fn keeps(rules: &Rules, level: &str, attributes: &[(&str, &str)], trace: &[u8]) -> bool {
        let attributes = attributes
            .iter()
            .map(|(key, value)| ((*key).into(), (*value).into()));
        let subject = Subject {
            id: Uuid::nil(),
            service: "shop",
            level: Some(level),
            body: Some("GET /health"),
            span: None,
            trace,
            attributes: &attributes.collect(),
            resource: &Attributes::new(),
            bytes: 10,
        };
        rules.keeps(&subject, Utc::now(), &mut Buckets::default())
    }

    #[test]
    fn by_severity_with_exceptions() {
        let config = json!({"actions": {"DEBUG": {"type": "drop"}, "INFO": {"type": "sample", "rate": 0.3}},
            "always_keep": {"status_gte": 500}});
        let rules = rules(&[stored("severity_sampling", config)]);
        assert!(!keeps(&rules, "debug", &[], b"x"));
        assert!(keeps(&rules, "debug", &[("http.status_code", "503")], b"x"));
        assert!(keeps(&rules, "error", &[], b"x"));
        let kept = (0..10_000_u32).filter(|trace| keeps(&rules, "info", &[], &trace.to_be_bytes()));
        let kept = kept.count();
        assert!((2800..3200).contains(&kept), "{kept}");
    }

    #[test]
    fn the_first_that_fits_decides() {
        let leaf =
            json!({"key": "message", "type": "log", "operator": "icontains", "value": "HEALTH"});
        let drop = stored(
            "path_drop",
            json!({"filter_group": {"type": "AND", "values": [leaf]}}),
        );
        let keep = stored("severity_sampling", json!({"actions": {}}));
        assert!(!keeps(&rules(&[drop]), "info", &[], b""));
        let drop = stored("path_drop", json!({"patterns": ["^/internal"]}));
        let both = rules(&[keep, drop]);
        assert!(keeps(&both, "info", &[("path", "/internal/x")], b""));
        let drop = stored("path_drop", json!({"patterns": ["^/internal"]}));
        assert!(!keeps(
            &rules(&[drop]),
            "info",
            &[("http.route", "/internal/x")],
            b""
        ));
    }

    #[test]
    fn a_limit_refills() {
        let rules = rules(&[stored(
            "rate_limit",
            json!({"logs_per_second": 2, "burst_logs": 3}),
        )]);
        let mut buckets = Buckets::default();
        let nothing = Attributes::new();
        let subject = Subject {
            id: Uuid::nil(),
            service: "",
            level: None,
            body: None,
            span: Some(("a", 1, 0)),
            trace: b"",
            attributes: &nothing,
            resource: &nothing,
            bytes: 1,
        };
        let now = Utc::now();
        let mut kept = |now| {
            (0..10)
                .filter(|_| rules.keeps(&subject, now, &mut buckets))
                .count()
        };
        assert_eq!(kept(now), 3);
        assert_eq!(kept(now + TimeDelta::seconds(1)), 2);
        assert_eq!(kept(now), 0);
        let dropped = buckets.take_dropped();
        assert_eq!(dropped.into_values().collect::<Vec<_>>(), [7 + 8 + 10]);
        assert!(buckets.take_dropped().is_empty());
    }

    #[test]
    fn mistakes_are_refused() {
        for (kind, config) in [
            ("path_drop", json!({"patterns": ["(["]})),
            (
                "path_drop",
                json!({"filter_group": {"type": "AND", "values": []}}),
            ),
            ("path_drop", json!([])),
            ("rate_limit", json!({})),
            (
                "rate_limit",
                json!({"logs_per_second": 5, "kb_per_second": 5}),
            ),
            ("rate_limit", json!({"logs_per_second": 5, "burst_logs": 1})),
            ("other", json!({})),
        ] {
            assert!(
                compile(&stored(kind, config.clone()), &mut Budget::default()).is_err(),
                "{kind} {config}"
            );
        }
    }
}
