//! Makes the query for the members of a cohort.

use std::collections::{BTreeSet, HashMap};

use app_core::error::ApiError;
use app_core::ids::ProjectId;
use app_core::json;
use app_query::engine::Target;
use app_query::filters::{Scope, date_conditions};
use app_query::hogql::ast::{CompareOp, Expr, Query};
use app_query::hogql::build::*;
use app_query::hogql::error::{Error, Span as Place};
use serde_json::Value;

use crate::criteria::{self, Behaviour, Compare, Count, Criterion, Kind, Node, Subject, Window};

/// The cohorts and actions that criteria can name. Deleted ones are left out.
pub struct Known {
    cohorts: HashMap<i64, Definition>,
    /// The steps as JSON text.
    actions: HashMap<i64, String>,
}

struct Definition {
    name: String,
    is_static: bool,
    /// JSON text. All of a project are in memory together, and as values each could take many
    /// times as much.
    filters: String,
}

impl Definition {
    /// Null if they cannot be read. True if they have a number above 1e308, which is text then.
    fn filters(&self) -> (Value, bool) {
        json::read(&self.filters).unwrap_or_default()
    }

    fn criteria(&self) -> Result<criteria::Criteria, String> {
        criteria::read(&self.filters().0)
    }
}

impl Known {
    pub async fn load(postgres: &sqlx::PgPool, project: ProjectId) -> Result<Self, ApiError> {
        Self::load_in(&mut *postgres.acquire().await?, project).await
    }

    /// The same in a transaction, which must not wait for another connection.
    pub async fn load_in(
        db: &mut sqlx::PgConnection,
        project: ProjectId,
    ) -> Result<Self, ApiError> {
        // One that cannot be read must only stop the cohorts that use it.
        let cohorts: Vec<(i64, String, bool, String)> = sqlx::query_as(
            "SELECT id, name, is_static, filters::text FROM cohorts
             WHERE project_id = $1 AND deleted_at IS NULL",
        )
        .bind(project)
        .fetch_all(&mut *db)
        .await?;
        let actions: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, steps::text FROM actions WHERE project_id = $1 AND deleted_at IS NULL",
        )
        .bind(project)
        .fetch_all(db)
        .await?;
        let cohorts = cohorts.into_iter().map(|(id, name, is_static, filters)| {
            let definition = Definition {
                name,
                is_static,
                filters,
            };
            (id, definition)
        });
        Ok(Self {
            cohorts: cohorts.collect(),
            actions: actions.into_iter().collect(),
        })
    }

    /// As if the cohort had been saved with these filters.
    pub fn replace(&mut self, id: i64, name: &str, filters: &Value) {
        let definition = Definition {
            name: name.to_owned(),
            is_static: false,
            filters: filters.to_string(),
        };
        self.cohorts.insert(id, definition);
    }

    /// What these criteria name themselves and does not exist.
    pub fn missing(&self, filters: &Value) -> BTreeSet<Missing> {
        let Ok(criteria) = criteria::read(filters) else {
            return BTreeSet::new();
        };
        let cohorts = criteria.root.cohorts().into_iter();
        let cohorts = cohorts.filter(|id| !self.cohorts.contains_key(id));
        let actions = criteria.root.actions().into_iter();
        let actions = actions.filter(|id| !self.actions.contains_key(id));
        let actions = actions.map(Missing::Action);
        cohorts.map(Missing::Cohort).chain(actions).collect()
    }

    /// Dynamic cohorts whose members depend on this one, also through others.
    pub fn dependents(&self, id: i64) -> Vec<i64> {
        let dynamic = { self.cohorts.iter() }.filter(|(_, definition)| !definition.is_static);
        let uses: Vec<_> = dynamic
            .filter_map(|(&id, definition)| Some((id, definition.criteria().ok()?.root.cohorts())))
            .collect();
        let mut found = vec![id];
        let mut next = 0;
        while let Some(&used) = found.get(next) {
            next += 1;
            for (id, cohorts) in &uses {
                let id = *id;
                if !found.contains(&id) && cohorts.contains(&used) {
                    found.push(id);
                }
            }
        }
        found.remove(0);
        found
    }

    /// The definitions of a dynamic cohort and of all others that it is made of.
    fn parts(&self, id: i64) -> impl Iterator<Item = &Definition> {
        let mut pending = vec![id];
        let mut next = 0;
        std::iter::from_fn(move || {
            while let Some(id) = pending.get(next) {
                next += 1;
                let Some(definition) = self.cohorts.get(id).filter(|cohort| !cohort.is_static)
                else {
                    continue;
                };
                if let Ok(criteria) = definition.criteria() {
                    for id in criteria.root.cohorts() {
                        if !pending.contains(&id) {
                            pending.push(id);
                        }
                    }
                }
                return Some(definition);
            }
            None
        })
    }

    /// Whether a cohort needs events, also through others. Flags cannot use it then.
    pub fn is_behavioural(&self, id: i64) -> bool {
        self.parts(id).any(|definition| {
            let criteria = definition.criteria();
            criteria.is_ok_and(|criteria| criteria.root.is_behavioural())
        })
    }

    /// Whether a number above 1e308 stops its calculation, also through others. It is the
    /// same at PostHog.
    pub fn has_huge_number(&self, id: i64) -> bool {
        self.parts(id).any(|definition| definition.filters().1)
    }
}

/// About a number above 1e308.
pub const TOO_LARGE: &str = "The criteria have a number that is too large. Change it.";

/// Criteria and groups in one query, with those of the cohorts that a cohort is made of. Each of
/// them can name the next one many times, which would fill the memory.
const MAX_PARTS: usize = 10_000;

fn wrong(message: impl Into<String>) -> Error {
    Error::new(message, Place::default())
}

type Result<T, E = Error> = std::result::Result<T, E>;

struct Planner<'a> {
    target: &'a Target,
    known: &'a Known,
    /// The cohorts that are being worked on, to find circles.
    path: Vec<i64>,
    /// How many more criteria fit into the query.
    left: usize,
    /// Names of what is used but does not exist any more.
    missing: BTreeSet<Missing>,
}

/// Projects that were moved here can have criteria on what was deleted before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Missing {
    Cohort(i64),
    Action(i64),
}

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cohort(id) => write!(f, "cohort {id}"),
            Self::Action(id) => write!(f, "action {id}"),
        }
    }
}

/// The ids of all members of the dynamic cohort `id`. A cohort inside a cohort
/// is put in with its criteria, so that the result does not depend on when the other one
/// was calculated. Also gives what it names and does not exist: nobody is in such a cohort,
/// and nobody did such an action, as in PostHog.
pub fn members(target: &Target, known: &Known, id: i64) -> Result<(Query, BTreeSet<Missing>)> {
    let mut planner = Planner {
        target,
        known,
        path: vec![],
        left: MAX_PARTS,
        missing: BTreeSet::new(),
    };
    let condition = planner.cohort(id)?;
    let query = select([field(["persons", "id"])]).from("persons");
    Ok((query.filter(condition).build(), planner.missing))
}

fn op(compare: Compare) -> CompareOp {
    match compare {
        Compare::Exactly => CompareOp::Eq,
        Compare::AtLeast => CompareOp::GtEq,
        Compare::AtMost => CompareOp::LtEq,
        Compare::More => CompareOp::Gt,
        Compare::Less => CompareOp::Lt,
    }
}

fn is(count: Count, value: Expr) -> Expr {
    compare(op(count.compare), value, i64::from(count.number))
}

fn time() -> Expr {
    field(["events", "timestamp"])
}

impl Planner<'_> {
    fn cohort(&mut self, id: i64) -> Result<Expr> {
        let Some(definition) = self.known.cohorts.get(&id) else {
            self.missing.insert(Missing::Cohort(id));
            return Ok(false.into());
        };
        if definition.is_static {
            return Ok(compare(CompareOp::InCohort, field(["persons", "id"]), id));
        }
        if self.path.contains(&id) || self.path.len() > 20 {
            let message = format!("The cohort '{}' depends on itself.", definition.name);
            return Err(wrong(message));
        }
        self.path.push(id);
        // PostHog keeps such a cohort and fails to calculate it.
        let criteria = match definition.filters() {
            (_, true) => Err(TOO_LARGE.to_owned()),
            (filters, false) => criteria::read(&filters),
        };
        let criteria = criteria.map_err(|error| match self.path.len() {
            1 => wrong(error),
            _ => wrong(format!("In the cohort '{}': {error}", definition.name)),
        })?;
        let mut all = vec![self.node(&criteria.root)?];
        if criteria.filter_test_accounts {
            // The others are about events, or could be this cohort.
            let filters = self.target.team.test_account_filters.as_array();
            let filters = filters.into_iter().flatten();
            for filter in filters.filter(|filter| filter["type"] == "person") {
                all.push(self.target.filter("persons", Scope::Person, filter)?);
            }
        }
        self.path.pop();
        Ok(and(all))
    }

    fn node(&mut self, node: &Node) -> Result<Expr> {
        self.left = self.left.checked_sub(1).ok_or_else(|| {
            wrong("With those of the cohorts in it, the cohort has more than 10,000 criteria.")
        })?;
        let mut nodes = |list: &[Node]| {
            let list = list.iter().map(|node| self.node(node));
            list.collect::<Result<Vec<_>>>()
        };
        match node {
            Node::All(list) => Ok(and(nodes(list)?)),
            Node::Any(list) => Ok(or(nodes(list)?)),
            Node::One { what, negated } => {
                let condition = match what {
                    Criterion::Person(filter) => {
                        self.target.filter("persons", Scope::Person, filter)?
                    }
                    Criterion::Cohort(id) => self.cohort(*id)?,
                    Criterion::Behaviour(behaviour) => {
                        let query = self.behaviour(behaviour)?;
                        compare(CompareOp::In, field(["persons", "id"]), query)
                    }
                };
                let is_gone =
                    matches!(what, Criterion::Cohort(id) if !self.known.cohorts.contains_key(id));
                // PostHog does not turn this one around.
                Ok(match *negated && !is_gone {
                    true => not(condition),
                    false => condition,
                })
            }
        }
    }

    fn subject(&mut self, subject: &Subject) -> Result<Expr> {
        match subject {
            Subject::Event(name) => Ok(eq(field(["events", "event"]), name.as_str())),
            Subject::Action(id) => match self.known.actions.get(id) {
                Some(steps) => {
                    let steps = json::read(steps).unwrap_or_default().0;
                    self.target.action("events", &steps)
                }
                None => {
                    self.missing.insert(Missing::Action(*id));
                    Ok(false.into())
                }
            },
        }
    }

    /// `time` is in the window, which ends now if it has no end.
    fn within(&self, window: &Window, time: &Expr) -> Result<Expr> {
        let clock = self.target.clock;
        let range = clock.range(Some(&window.from), window.to.as_deref(), false);
        let mut range = range.map_err(|text| wrong(format!("`{text}` is not a date.")))?;
        if range.to.is_none() {
            range.to = Some(clock.now);
            range.to_inclusive = true;
        }
        Ok(and(date_conditions(&range, time)))
    }

    /// When a window that starts so long ago begins.
    fn start(&self, ago: &str) -> Result<Expr> {
        let range = self.target.clock.range(Some(ago), None, false);
        let from = range.ok().and_then(|range| range.from);
        let from = from.ok_or_else(|| wrong(format!("`{ago}` is not a date.")))?;
        Ok(from.into())
    }

    /// The ids of the persons who did it.
    fn behaviour(&mut self, behaviour: &Behaviour) -> Result<Query> {
        let event = self.subject(&behaviour.event)?;
        let filters = match &behaviour.filters {
            Value::Null => None,
            Value::Array(list) if list.is_empty() => None,
            filters => Some(self.target.filter("events", Scope::Event, filters)?),
        };
        let matches = and([event.clone()].into_iter().chain(filters.clone()));
        let events = |condition: Expr| {
            let person = field(["events", "person_id"]);
            let query = select([person.clone()]).from("events").filter(condition);
            query.group_by([person])
        };
        let not_future = compare(CompareOp::LtEq, time(), self.target.clock.now);
        let query = match &behaviour.kind {
            Kind::Did(window) => events(matches).filter(self.within(window, &time())?),
            Kind::Times(window, count) => events(matches)
                .filter(self.within(window, &time())?)
                .having(is(*count, call("count", []))),
            Kind::First(window) => {
                // As in PostHog: the first of all such events must also meet the filters.
                let first = call("min", [time()]);
                let query = events(event).filter(not_future);
                let query = query.having(self.within(window, &first)?);
                match filters {
                    Some(filters) => query.having(eq(first, call("minIf", [time(), filters]))),
                    None => query,
                }
            }
            Kind::Sequence {
                window,
                then,
                within,
            } => {
                let then = self.subject(then)?;
                // The function needs a number without a sign, which `abs` gives.
                let moment = call("abs", [call("toUnixTimestamp64Milli", [time()])]);
                let length = Expr::from(within.seconds() * 1_000);
                let steps = [moment, matches.clone(), then.clone()];
                events(or([matches, then]))
                    .filter(self.within(window, &time())?)
                    .having(eq(call_with("windowFunnel", [length], steps), 2_i64))
            }
            Kind::Regularly {
                count,
                length,
                periods,
                at_least,
            } => {
                // Up to the end of yesterday, as in PostHog.
                let limits = (0..=*periods).map(|number| match number {
                    0 => self.start("-0d"),
                    number => self.start(&length.ago(number)),
                });
                let limits = limits.collect::<Result<Vec<_>>>()?;
                let after = |limit: &Expr| compare(CompareOp::GtEq, time(), limit.clone());
                let before = |limit: &Expr| compare(CompareOp::Lt, time(), limit.clone());
                let hits = limits.windows(2).map(|limits| {
                    let period = and([after(&limits[1]), before(&limits[0])]);
                    let found = call("countIf", [period]);
                    // A period without any event never counts.
                    let some = compare(CompareOp::Gt, found.clone(), 0_i64);
                    let hit = and([some, is(*count, found)]);
                    call("if", [hit, 1_i64.into(), 0_i64.into()])
                });
                let hits = hits.reduce(|sum, hit| {
                    arithmetic(app_query::hogql::ast::ArithmeticOp::Add, sum, hit)
                });
                let hits = hits.unwrap_or_else(|| 0_i64.into());
                let whole = and([after(&limits[limits.len() - 1]), before(&limits[0])]);
                let least = i64::from(*at_least);
                events(matches)
                    .filter(whole)
                    .having(compare(CompareOp::GtEq, hits, least))
            }
            Kind::Stopped { window, recent } => {
                let last = call("max", [time()]);
                let recent = self.start(&recent.ago(1))?;
                events(matches)
                    .filter(not_future)
                    .filter(compare(
                        CompareOp::GtEq,
                        time(),
                        self.start(&window.ago(1))?,
                    ))
                    .having(compare(CompareOp::Lt, last, recent))
            }
            Kind::Restarted { window, recent } => {
                let from = self.start(&window.ago(1))?;
                let recent = self.start(&recent.ago(1))?;
                let between = and([
                    compare(CompareOp::GtEq, time(), from.clone()),
                    compare(CompareOp::Lt, time(), recent.clone()),
                ]);
                events(matches)
                    .filter(not_future)
                    .having(compare(CompareOp::Lt, call("min", [time()]), from))
                    .having(compare(CompareOp::GtEq, call("max", [time()]), recent))
                    .having(eq(call("countIf", [between]), 0_i64))
            }
        };
        Ok(query.build())
    }
}
