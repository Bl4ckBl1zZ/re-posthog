//! Paths of the people in a funnel.
//!
//! Who they are and when they did the step is known here and not in ClickHouse, so it
//! gives the events of everyone, and this cuts them into paths by the rules of `paths`.

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use app_core::error::ApiError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::actors::DataPoint;
use super::funnels::{FunnelsQuery, Someone, known_actor};
use super::paths::{Edge, Paths};
use super::range::Range;
use super::{Insight, Made, bad, hogql, read};
use crate::execute::RunError;
use crate::hogql::ast::Column;
use crate::hogql::build::*;

/// More different edges than this need too much memory.
const MAX_EDGES: usize = 500_000;
/// And so do more bytes of their names.
const MAX_TEXT: usize = 64 << 20;

/// Each edge with how often it was taken, and for how many microseconds in all.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Edges {
    bytes: usize,
    all: HashMap<String, (i64, i64)>,
}

impl Edges {
    fn add(&mut self, path: &[(i64, &str)]) {
        for (place, pair) in (1..).zip(path.windows(2)) {
            let key = format!("{place}_{}\0{}_{}", pair[0].1, place + 1, pair[1].1);
            if !self.all.contains_key(&key) {
                self.bytes += key.len();
            }
            let edge = self.all.entry(key).or_default();
            edge.0 += 1;
            edge.1 += pair[1].0 - pair[0].0;
        }
    }

    fn are_too_many(&self) -> bool {
        self.all.len() > MAX_EDGES || self.bytes > MAX_TEXT
    }
}

/// `funnelPathsFilter` of a paths query.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct FunnelPaths {
    funnel_path_type: Option<String>,
    funnel_source: Value,
    funnel_step: Option<i64>,
}

/// How to cut the events of a person into paths. Times are in microseconds.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Cut {
    pub steps: usize,
    /// A longer break begins a new path.
    pub pause: i64,
    pub start: Option<String>,
    pub end: Option<String>,
}

type Step = (i64, String);

const LEFT_OUT: &str = "...";

impl Cut {
    /// Gives each path of a person to `each`.
    pub fn paths(&self, mut events: Vec<Step>, mut each: impl FnMut(&[(i64, &str)])) {
        events.sort_unstable();
        let is_same = |a: &Step, b: &Step| b.0 - a.0 < self.pause;
        for path in events.chunk_by(is_same) {
            // Of the same step several times in a row, the last one stays. A step without
            // a name at the end is left out, as in PostHog.
            let next = path[1..].iter().map(|step| step.1.as_str()).chain([""]);
            let compact: Vec<(i64, &str)> = path
                .iter()
                .zip(next)
                .filter(|(step, next)| step.1 != *next)
                .map(|(step, _)| (step.0, step.1.as_str()))
                .collect();
            if let Some(path) = self.limited(&compact)
                && !path.is_empty()
            {
                each(&path);
            }
        }
    }

    /// The part between the points. `None` if they are not in the path.
    fn limited<'a>(&self, path: &[(i64, &'a str)]) -> Option<Vec<(i64, &'a str)>> {
        let place =
            |path: &[(i64, &str)], point: &String| path.iter().position(|(_, step)| step == point);
        let steps = self.steps;
        match (&self.start, &self.end) {
            (None, None) => Some(path[..path.len().min(steps)].to_vec()),
            (Some(start), None) => {
                let path = &path[place(path, start)?..];
                Some(path[..path.len().min(steps)].to_vec())
            }
            (None, Some(end)) => {
                let path = &path[..=place(path, end)?];
                Some(path[path.len().saturating_sub(steps)..].to_vec())
            }
            (Some(start), Some(end)) => {
                let path = &path[place(path, start)?..];
                let path = &path[..=place(path, end)?];
                if path.len() <= steps {
                    return Some(path.to_vec());
                }
                // The middle of a long path is left out.
                let half = steps / 2;
                let mut short = path[..half].to_vec();
                short.push((path[half].0, LEFT_OUT));
                short.extend(&path[path.len() - half..]);
                Some(short)
            }
        }
    }
}

/// When the events of someone count: from the first to the last of these moments.
type Windows = HashMap<String, (i64, i64)>;

struct Funnel {
    windows: Windows,
    cut: Cut,
}

impl Paths {
    async fn funnel(&self, insight: &Insight<'_>, of: &FunnelPaths) -> Result<Funnel, ApiError> {
        let query: FunnelsQuery = read(&of.funnel_source)?;
        let point: DataPoint = read(&json!({"funnelStep": of.funnel_step}))?;
        let window = query
            .plan(0)?
            .window()
            .num_microseconds()
            .unwrap_or(i64::MAX / 4);
        let kind = of.funnel_path_type.as_deref();
        let is_between = kind == Some("funnel_path_between_steps");
        if is_between && of.funnel_step == Some(1) {
            return Err(bad("There is no step before the first one."));
        }
        // Who left the funnel after a step has paths only when their time for the next
        // one is over, as in PostHog.
        let late = if of.funnel_step.is_some_and(|step| step < 0) {
            window
        } else {
            0
        };
        let when = |one: &Someone| match kind {
            Some("funnel_path_after_step") => Some(Some((one.time? + late, i64::MAX))),
            Some("funnel_path_before_step") => Some(Some((i64::MIN, one.time?))),
            Some("funnel_path_between_steps") => Some(Some((one.before?, one.time?))),
            _ => Some(None),
        };
        let people = insight.funnel_people(&query, &point, None).await?;
        let mut windows = HashMap::with_capacity(people.len());
        for one in people {
            match when(&one) {
                Some(Some(times)) => {
                    windows.insert(one.id, times);
                }
                Some(None) => return Err(bad("There is no such `funnelPathType`.")),
                // An optional step has no time.
                None => {}
            }
        }
        let filter = &self.filter;
        Ok(Funnel {
            windows,
            cut: Cut {
                steps: filter.step_limit.unwrap_or(super::paths::STEPS) as usize,
                pause: window,
                start: self.point(filter.start_point.as_ref()),
                end: self.point(filter.end_point.as_ref()),
            },
        })
    }

    /// Gives each path of the people in the funnel to `each`, with their id.
    async fn walk<S>(
        &self,
        insight: &Insight<'_>,
        of: &FunnelPaths,
        range: &Range,
        rules: &str,
        mut each: impl FnMut(&mut S, &str, &[(i64, &str)]) + Send,
        are_too_many: impl Fn(&S) -> bool + Send,
    ) -> Result<(S, Made), ApiError>
    where
        S: Default + serde::Serialize + serde::de::DeserializeOwned + Send,
    {
        let query: FunnelsQuery = read(&of.funnel_source)?;
        let Funnel { windows, cut } = self.funnel(insight, of).await?;
        let make = || {
            let actor = insight.funnel_actor(&query)?;
            let events = self.events(insight, range, false)?;
            let known = known_actor(&actor);
            let is_person = known.is_empty();
            let events = events.filter(and(known));
            let actor = call("toString", [actor]);
            let events = events.column(actor.named("actor")).build();
            let person = || field(["person"]);
            let own = select([
                field(["actor"]).named("actor"),
                call("toString", [field(["person_id"])]).named("person"),
                field(["at"]).named("at"),
                field(["item"]).named("item"),
            ]);
            let steps = call("groupArray", [tuple([field(["at"]), field(["item"])])]);
            let own = own.from_query(events, "events_of_paths").build();
            let grouped = |columns: [Column; 2]| {
                select(columns)
                    .from_query(own, "named")
                    .group_by([field(["actor"]), person()])
            };
            if is_person {
                let one = array([tuple([field(["actor"]), steps])]);
                return Ok(grouped([person().named("person"), one.named("all")]).build());
            }
            let each = tuple([field(["actor"]), steps]).named("one");
            let actors = grouped([person().named("person"), each]).build();
            let all = call("groupArray", [field(["one"])]).named("all");
            Ok(select([person().named("person"), all])
                .from_query(actors, "by_actor")
                .group_by([person()])
                .build())
        };
        // The answer depends on who was in the funnel.
        let mut sorted: Vec<_> = windows.iter().collect();
        sorted.sort_unstable();
        let mut hash = DefaultHasher::new();
        sorted.hash(&mut hash);
        let rules = format!("{rules} {cut:?} {} {:x}", windows.len(), hash.finish());
        let add = move |all: &mut S, line: &[u8]| {
            let row: (String, Vec<(String, Vec<Step>)>) = serde_json::from_slice(line)
                .map_err(|error| RunError::Other(app_core::clickhouse::Error::Result(error)))?;
            let (person, all_events) = row;
            // Paths are of persons, as in PostHog: those of several sessions in the funnel
            // go on from one to the next, each with its own time.
            let mut events = Vec::new();
            for (actor, own) in all_events {
                if let Some((from, to)) = windows.get(&actor) {
                    events.extend(own.into_iter().filter(|(at, _)| from <= at && at <= to));
                }
            }
            if events.is_empty() {
                return Ok(());
            }
            cut.paths(events, |path| each(all, &person, path));
            if are_too_many(all) {
                return Err(RunError::Limit(
                    "There are too many different steps. Group them, or choose fewer events.",
                ));
            }
            Ok(())
        };
        let query = make().map_err(hogql)?;
        insight.fold(&query, insight.age(range), rules, add).await
    }

    /// All edges, without the limits of their number.
    pub(super) async fn funnel_edges(
        &self,
        insight: &Insight<'_>,
        of: &FunnelPaths,
        range: &Range,
    ) -> Result<(Vec<Edge>, Made), ApiError> {
        let add = |all: &mut Edges, _: &str, path: &[(i64, &str)]| all.add(path);
        let walk = self.walk(insight, of, range, "edges", add, Edges::are_too_many);
        let (edges, made) = walk.await?;
        let edges = edges.all.into_iter().filter_map(|(key, (value, time))| {
            // Should a name have a NUL, the first one is taken for the end of the source.
            let (source, target) = key.split_once('\0')?;
            Some(Edge {
                source: source.to_owned(),
                target: target.to_owned(),
                value,
                microseconds: time as f64 / value as f64,
            })
        });
        Ok((edges.collect(), made))
    }

    /// The persons behind an edge, sorted.
    pub(super) async fn funnel_persons(
        &self,
        insight: &Insight<'_>,
        of: &FunnelPaths,
        range: &Range,
    ) -> Result<Vec<String>, ApiError> {
        let filter = &self.filter;
        let (from, to) = (filter.path_start_key.clone(), filter.path_end_key.clone());
        let last = filter.path_dropoff_key.clone();
        let rules = format!("persons {from:?} {to:?} {last:?}");
        type Persons = BTreeMap<String, i64>;
        let add = move |all: &mut Persons, person: &str, path: &[(i64, &str)]| {
            let name = |place: usize| format!("{}_{}", place + 1, path[place].1);
            let count = (0..path.len()).filter(|&place| match &last {
                Some(last) => place + 1 == path.len() && name(place) == *last,
                None => {
                    let source = place.checked_sub(1).map(name);
                    let is_from = from.is_none() || source == from;
                    is_from && to.as_ref().is_none_or(|to| name(place) == *to)
                }
            });
            let count = count.count() as i64;
            if count > 0 {
                *all.entry(person.to_owned()).or_default() += count;
            }
        };
        let walk = self.walk(insight, of, range, &rules, add, |_: &Persons| false);
        Ok(walk.await?.0.into_keys().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_are_too_many_sooner() {
        let mut edges = Edges::default();
        let names: Vec<String> = (0..5).map(|n| n.to_string().repeat(10 << 20)).collect();
        let path: Vec<_> = (0..).zip(names.iter().map(String::as_str)).collect();
        for _ in 0..5 {
            // The same edge again takes no more room.
            edges.add(&path[..3]);
        }
        assert!(!edges.are_too_many());
        assert!(edges.all.len() == 2 && edges.all.values().all(|edge| edge.0 == 5));
        edges.add(&path);
        assert!(edges.are_too_many());
    }

    fn paths(cut: &Cut, events: &[(i64, &str)]) -> Vec<String> {
        let events = events.iter().map(|(at, step)| (*at, (*step).to_owned()));
        let mut all = vec![];
        cut.paths(events.collect(), |path| {
            let steps: Vec<_> = path
                .iter()
                .map(|(at, step)| format!("{step}@{at}"))
                .collect();
            all.push(steps.join(" "));
        });
        all
    }

    /// The same rules as in the tests of paths in ClickHouse.
    #[test]
    fn cuts() {
        let cut = |steps, start: Option<&str>, end: Option<&str>| Cut {
            steps,
            pause: 100,
            start: start.map(str::to_owned),
            end: end.map(str::to_owned),
        };
        let events = [
            (1, "a"),
            (2, "b"),
            (3, "b"),
            (0, "a"),
            (102, "c"),
            (203, "a"),
            (204, "d"),
        ];
        for (cut, expected) in [
            (cut(5, None, None), vec!["a@1 b@3 c@102", "a@203 d@204"]),
            (cut(2, None, None), vec!["a@1 b@3", "a@203 d@204"]),
            (cut(5, Some("b"), None), vec!["b@3 c@102"]),
            (cut(2, None, Some("c")), vec!["b@3 c@102"]),
            (cut(5, Some("a"), Some("c")), vec!["a@1 b@3 c@102"]),
            (cut(2, Some("a"), Some("c")), vec!["a@1 ...@3 c@102"]),
            (cut(5, Some("c"), Some("a")), vec![]),
        ] {
            assert_eq!(paths(&cut, &events), expected, "{cut:?}");
        }
        // A step without a name counts, but not at the end.
        let cut = cut(5, None, None);
        assert_eq!(
            paths(&cut, &[(1, "a"), (2, ""), (3, "b"), (4, "")]),
            ["a@1 @2 b@3"]
        );
        assert_eq!(paths(&cut, &[(1, "")]), Vec::<String>::new());
    }
}
