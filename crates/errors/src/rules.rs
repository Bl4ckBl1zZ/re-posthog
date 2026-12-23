//! Rules of a project about its exceptions: group, drop, assign or mark them.
//!
//! The filters are PostHog's property groups. They are checked here and not in
//! ClickHouse, since they decide before an event is stored.

use app_core::ids::TeamId;
use app_core::patterns::{self, Budget, LeftOut, MAX_STORED, Pattern};
use futures::TryStreamExt as _;
use serde_json::{Map, Value};
use sqlx::types::Json;
use uuid::Uuid;

const MAX_DEPTH: usize = 5;
const MAX_FILTERS: usize = 100;

/// Whether a user can see the project of the environment `$1`.
macro_rules! can_see {
    ($user:literal) => {
        concat!(
            "EXISTS (SELECT FROM teams t JOIN projects p ON p.id = t.project_id \
             JOIN organization_members m ON m.organization_id = p.organization_id \
             JOIN organizations o ON o.id = p.organization_id \
             JOIN users u ON u.id = m.user_id WHERE t.id = $1 AND u.is_active AND u.id = ",
            $user,
            " AND address_allowed(u.email, o.allowed_domains) \
             AND (NOT o.enforce_2fa OR EXISTS (SELECT FROM totp_devices d \
             WHERE d.user_id = u.id AND d.confirmed_at IS NOT NULL)) \
             AND (NOT p.is_private OR m.level >= 8 OR EXISTS (SELECT FROM project_members pm \
             WHERE pm.project_id = p.id AND pm.user_id = u.id)))"
        )
    };
}
pub(crate) use can_see;

pub struct Rule {
    pub id: Uuid,
    pub kind: String,
    pub assignee: Option<i64>,
    pub sampling_rate: f64,
    pub severity: Option<String>,
    pub tag: Option<String>,
    filter: Filter,
}

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    kind: String,
    assignee_id: Option<i64>,
    sampling_rate: f64,
    severity: Option<String>,
    tag: Option<String>,
    /// None if they are too large.
    filters: Option<Json<Value>>,
}

/// Rules of a team.
#[derive(Default)]
struct Loaded {
    rules: Vec<Rule>,
    left_out: Vec<(Uuid, LeftOut)>,
    budget: Budget,
}

/// All rules of a team, in their order. Broken ones, such as from an older version, are
/// left out, and so are those for which there is no memory.
pub async fn load(db: &sqlx::PgPool, team: TeamId) -> sqlx::Result<Vec<Rule>> {
    let loaded = read(db, team, None).await?;
    patterns::warn_left_out("exceptions", team, loaded.left_out.len());
    Ok(loaded.rules)
}

/// Rules that do nothing.
pub async fn left_out(db: &sqlx::PgPool, team: TeamId) -> sqlx::Result<Vec<(Uuid, LeftOut)>> {
    let _one = patterns::one_at_a_time().await;
    Ok(read(db, team, None).await?.left_out)
}

/// Checks the filters of a rule, new or in place of `id`, together with all other rules. The
/// error is for the person who writes it.
pub async fn check(
    db: &sqlx::PgPool,
    team: TeamId,
    id: Option<Uuid>,
    filters: &Value,
) -> sqlx::Result<Result<(), String>> {
    let _one = patterns::one_at_a_time().await;
    let mut others = read(db, team, id).await?;
    Ok(Filter::read(filters, &mut others.budget).map(|_| ()))
}

async fn read(db: &sqlx::PgPool, team: TeamId, without: Option<Uuid>) -> sqlx::Result<Loaded> {
    // Nobody gets new issues of a project that they cannot see any more.
    let mut rows = sqlx::query_as::<_, Row>(concat!(
        "SELECT id, kind, CASE WHEN ",
        can_see!("assignee_id"),
        " THEN assignee_id END AS assignee_id, sampling_rate, severity, tag, \
         CASE WHEN octet_length(filters::text) <= $2 THEN filters END AS filters \
         FROM error_rules \
         WHERE team_id = $1 AND id IS DISTINCT FROM $3 ORDER BY order_key, created_at, id",
    ))
    .bind(team)
    .bind(MAX_STORED)
    .bind(without)
    // One by one, as all together can be large.
    .fetch(db);
    let mut loaded = Loaded::default();
    while let Some(row) = rows.try_next().await? {
        let filters = row.filters.map_or(Value::Null, |filters| filters.0);
        match Filter::read(&filters, &mut loaded.budget) {
            Ok(filter) => loaded.rules.push(Rule {
                id: row.id,
                kind: row.kind,
                assignee: row.assignee_id,
                sampling_rate: row.sampling_rate,
                severity: row.severity,
                tag: row.tag,
                filter,
            }),
            Err(_) => loaded.left_out.push((row.id, loaded.budget.why())),
        }
    }
    Ok(loaded)
}

impl Rule {
    pub fn matches(&self, properties: &Map<String, Value>) -> bool {
        self.filter.matches(properties)
    }

    /// The same event always gets the same answer.
    pub fn takes(&self, event: Uuid) -> bool {
        let share = (event.as_u128() & 0xffff_ffff) as f64 / f64::from(u32::MAX);
        self.sampling_rate >= 1.0 || share < self.sampling_rate
    }
}

pub enum Filter {
    All(Vec<Filter>),
    Any(Vec<Filter>),
    One(Condition),
}

pub struct Condition {
    key: String,
    is_negated: bool,
    test: Test,
}

enum Test {
    IsSet,
    Equals(Vec<String>),
    /// In lower case.
    Contains(Vec<String>),
    Matches(Vec<Pattern>),
    Compare(std::cmp::Ordering, bool, f64),
}

impl Filter {
    /// The error is for the person who writes the rule.
    pub fn read(filters: &Value, budget: &mut Budget) -> Result<Self, String> {
        budget.rule(filters.to_string().len())?;
        let mut count = 0;
        let filter = Self::nested(filters, 0, &mut count, budget)?;
        match count {
            0 => Err("A rule needs at least one filter.".to_owned()),
            1..=MAX_FILTERS => Ok(filter),
            _ => Err(format!("At most {MAX_FILTERS} filters.")),
        }
    }

    fn nested(
        filter: &Value,
        depth: usize,
        count: &mut usize,
        budget: &mut Budget,
    ) -> Result<Self, String> {
        if depth > MAX_DEPTH {
            return Err("The filters are nested too deeply.".to_owned());
        }
        let Some(values) = filter.get("values").and_then(Value::as_array) else {
            *count += 1;
            return Ok(Self::One(Condition::read(filter, budget)?));
        };
        let all = values
            .iter()
            .map(|one| Self::nested(one, depth + 1, count, budget));
        let all = all.collect::<Result<Vec<_>, _>>()?;
        match filter["type"].as_str().unwrap_or("AND") {
            kind if kind.eq_ignore_ascii_case("and") => Ok(Self::All(all)),
            kind if kind.eq_ignore_ascii_case("or") => Ok(Self::Any(all)),
            _ => Err("The type of a group is AND or OR.".to_owned()),
        }
    }

    pub fn matches(&self, properties: &Map<String, Value>) -> bool {
        match self {
            Self::All(all) => all.iter().all(|one| one.matches(properties)),
            // An empty group is no condition.
            Self::Any(any) => any.is_empty() || any.iter().any(|one| one.matches(properties)),
            Self::One(condition) => condition.matches(properties),
        }
    }
}

impl Condition {
    fn read(filter: &Value, budget: &mut Budget) -> Result<Self, String> {
        let kind = filter["type"].as_str().unwrap_or("event");
        if kind != "event" {
            return Err("Rules can only use properties of the event.".to_owned());
        }
        let key = filter["key"].as_str().filter(|key| !key.is_empty());
        let key = key.ok_or("A filter has no property.")?.to_owned();
        let texts = || match &filter["value"] {
            Value::Null => vec![],
            Value::Array(items) => items.iter().map(text).collect(),
            one => vec![text(one)],
        };
        let operator = filter["operator"].as_str().unwrap_or("exact");
        let is_negated = ["is_not", "is_not_set"].contains(&operator)
            || (operator.starts_with("not_") && operator != "not_in");
        let test = match operator {
            "is_set" | "is_not_set" => Test::IsSet,
            "exact" | "is_not" => Test::Equals(texts()),
            "icontains" | "not_icontains" | "icontains_multi" | "not_icontains_multi" => {
                Test::Contains(texts().iter().map(|text| text.to_lowercase()).collect())
            }
            "regex" | "not_regex" => {
                let texts = texts();
                let patterns = texts.iter().map(|text| budget.pattern(text, false));
                Test::Matches(patterns.collect::<Result<_, _>>()?)
            }
            "gt" | "gte" | "lt" | "lte" => {
                let number = texts().first().and_then(|text| text.trim().parse().ok());
                let number = number.ok_or("This filter needs a number.")?;
                let order = match operator.starts_with("gt") {
                    true => std::cmp::Ordering::Greater,
                    false => std::cmp::Ordering::Less,
                };
                Test::Compare(order, operator.ends_with("te"), number)
            }
            other => return Err(format!("Rules do not have the operator `{other}`.")),
        };
        let is_empty = match &test {
            Test::Equals(list) | Test::Contains(list) => list.is_empty(),
            Test::Matches(list) => list.is_empty(),
            _ => false,
        };
        if is_empty {
            return Err(format!("The filter on `{key}` has no value."));
        }
        Ok(Self {
            key,
            is_negated,
            test,
        })
    }

    /// Of a list, one item is enough.
    fn matches(&self, properties: &Map<String, Value>) -> bool {
        let found = match properties.get(&self.key) {
            None | Some(Value::Null) => false,
            Some(Value::Array(items)) => match self.test {
                Test::IsSet => !items.is_empty(),
                _ => items.iter().any(|item| self.test.holds(item)),
            },
            Some(value) => self.test.holds(value),
        };
        found != self.is_negated
    }
}

impl Test {
    fn holds(&self, value: &Value) -> bool {
        match self {
            Self::IsSet => true,
            Self::Equals(all) => all.contains(&text(value)),
            Self::Contains(parts) => {
                let value = text(value).to_lowercase();
                parts.iter().any(|part| value.contains(part))
            }
            Self::Matches(patterns) => {
                let value = text(value);
                patterns.iter().any(|pattern| pattern.is_match(&value))
            }
            Self::Compare(order, or_equal, limit) => {
                let number = text(value).trim().parse::<f64>().ok();
                let found = number.and_then(|number| number.partial_cmp(limit));
                found.is_some_and(|found| found == *order || (*or_equal && found.is_eq()))
            }
        }
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(key: &str, operator: &str, value: Value) -> bool {
        let filter = json!({"type": "AND", "values": [
            {"key": key, "operator": operator, "value": value, "type": "event"}]});
        let properties = json!({"$exception_types": ["TypeError", "Error"], "n": 5,
            "url": "https://a.com/Shop", "$exception_handled": false});
        let filter = Filter::read(&filter, &mut Budget::default()).unwrap();
        filter.matches(properties.as_object().unwrap())
    }

    #[test]
    fn operators() {
        assert!(check(
            "$exception_types",
            "exact",
            json!(["Error", "Other"])
        ));
        assert!(!check("$exception_types", "is_not", json!("Error")));
        assert!(check("$exception_types", "is_not", json!("Other")));
        assert!(check("url", "icontains", json!("shop")));
        assert!(!check("url", "not_icontains", json!("SHOP")));
        assert!(check("url", "regex", json!("^https?://a\\.")));
        assert!(check("n", "gte", json!(5)));
        assert!(!check("n", "gt", json!("5")));
        assert!(check("n", "lt", json!(5.5)));
        assert!(check("$exception_handled", "exact", json!(["false"])));
        assert!(check("url", "is_set", Value::Null));
        assert!(check("other", "is_not_set", Value::Null));
        assert!(!check("other", "exact", json!("x")));
    }

    #[test]
    fn groups() {
        let one = |value: &str| json!({"key": "a", "value": value, "type": "event"});
        let any = json!({"type": "OR", "values": [one("1"), {"type": "AND",
            "values": [one("2"), {"key": "b", "operator": "is_set"}]}]});
        let filter = Filter::read(&any, &mut Budget::default()).unwrap();
        let matches = |properties: Value| filter.matches(properties.as_object().unwrap());
        assert!(matches(json!({"a": 1})));
        assert!(!matches(json!({"a": 2})));
        assert!(matches(json!({"a": 2, "b": 0})));
    }

    #[test]
    fn what_cannot_be_saved() {
        let read = |filter: Value| Filter::read(&filter, &mut Budget::default()).is_err();
        assert!(read(json!({"type": "AND", "values": []})));
        assert!(read(json!({"key": "a", "operator": "regex", "value": "("})));
        assert!(read(json!({"key": "a", "operator": "exact"})));
        assert!(read(json!({"key": "a", "type": "person", "value": "x"})));
        assert!(read(
            json!({"key": "a", "operator": "is_date_after", "value": "x"})
        ));
        assert!(read(
            json!({"type": "XOR", "values": [{"key": "a", "value": "x"}]})
        ));
        assert!(read(json!(5)));
    }
}
