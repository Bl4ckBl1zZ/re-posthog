//! Funnels: how many people go from one step to the next, how long that takes, and
//! how it changes over time.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::iter;

use app_core::error::ApiError;
use app_core::query::QueryResponse;
use chrono::Duration;
use futures::stream::{self, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::actors::{DataPoint, Who};
use super::breakdown::{Breakdown, BreakdownInput, Kind};
use super::nodes::Node;
use super::range::{Bucket, DateInput, Interval, Range};
use super::steps::{Event, Reached, Rules, StepOrder, entrances, reached};
use super::trends::CompareInput;
use super::{Insight, Made, bad, hogql, read, resolved};
use crate::execute::RunError;
use crate::filters::wrong;
use crate::hogql::Error;
use crate::hogql::ast::{ArithmeticOp, CompareOp, Expr, Query};
use crate::hogql::build::*;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct FunnelsQuery {
    pub series: Vec<Node>,
    interval: Option<Interval>,
    date_range: Option<DateInput>,
    properties: Value,
    filter_test_accounts: Option<bool>,
    pub funnels_filter: Option<FunnelsFilter>,
    pub breakdown_filter: Option<BreakdownInput>,
    compare_filter: Option<CompareInput>,
    #[serde(rename = "aggregation_group_type_index")]
    pub group: Option<u8>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct FunnelsFilter {
    funnel_viz_type: Option<String>,
    funnel_order_type: Option<String>,
    funnel_window_interval: Option<i64>,
    funnel_window_interval_unit: Option<String>,
    funnel_from_step: Option<i64>,
    funnel_to_step: Option<i64>,
    #[serde(rename = "funnelAggregateByHogQL")]
    aggregate_by: Option<String>,
    breakdown_attribution_type: Option<String>,
    breakdown_attribution_value: Option<usize>,
    exclusions: Option<Vec<Exclusion>>,
    bin_count: Option<i64>,
    hide_incomplete_conversion_window_periods: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
struct Exclusion {
    #[serde(flatten)]
    node: Node,
    #[serde(rename = "funnelFromStep")]
    from: i64,
    #[serde(rename = "funnelToStep")]
    to: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Show {
    Steps,
    Trend,
    TimeToConvert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attribution {
    First,
    Last,
    /// Every step has the value.
    All,
    Step(usize),
}

/// The id of the group for everyone who is not in the only cohort of a breakdown.
const NOT_IN: i64 = 1 << 52;
const OTHER: &str = "Other";
/// Medians of more numbers are of a part of them, as in ClickHouse.
const SAMPLE: usize = 8192;
/// Different values of a breakdown, before the rare ones become "Other".
const MAX_VALUES: usize = 200_000;
const MICROS: f64 = 1e6;

/// The people of one cohort of a breakdown, or everyone.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Part {
    cohort: Option<i64>,
}

/// Everything that decides how the events of one actor are read.
#[derive(Debug, Clone)]
pub(super) struct Plan {
    pub rules: Rules,
    attribution: Attribution,
    /// How many texts a value of the breakdown has.
    width: usize,
    pub show: Show,
    from: usize,
    to: usize,
    /// When each interval starts, in microseconds.
    starts: Vec<i64>,
    /// The texts of each event end with its uuid, session and window.
    has_sessions: bool,
    /// The breakdown gives a text and not a list of texts. Then those without the step of
    /// the breakdown have the empty text, as in PostHog.
    is_plain: bool,
    packing: Option<Packing>,
}

/// The time of an event and its bits as one number, which takes half the memory in
/// ClickHouse and half the text on the way here: the microseconds since `base`, and
/// after them `bits` bits.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Packing {
    base: i64,
    bits: usize,
}

impl Packing {
    /// `None` if the numbers do not fit, as with many steps over many years.
    fn new(base: i64, end: i64, bits: usize) -> Option<Self> {
        let longest = u64::try_from(end.saturating_sub(base)).unwrap_or(0);
        let used = (u64::BITS - longest.leading_zeros()) as usize + bits;
        (used < 63).then_some(Self { base, bits })
    }

    fn unpack(self, packed: i64) -> (i64, u64) {
        let bits = packed & ((1 << self.bits) - 1);
        (self.base + (packed >> self.bits), bits as u64)
    }
}

/// What is needed besides the numbers.
#[derive(Debug, Clone, Copy, Default)]
struct Wanted<'a> {
    ids: bool,
    /// Only these actors.
    only: Option<&'a [String]>,
}

/// An actor behind a number of a funnel.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Someone {
    pub id: String,
    /// The time of the step, or of the last one before the drop, in microseconds. Not
    /// known for optional steps and in trends.
    pub time: Option<i64>,
    /// The time of the step before that one.
    pub before: Option<i64>,
    /// The uuid, session and window of the event of the step, if they were asked for.
    pub event: Vec<String>,
}

/// Someone who entered a funnel. Times are in microseconds. Kept without the names of the
/// fields, as there can be a million of them.
#[derive(Debug, Clone, Copy, Hash, Serialize, Deserialize)]
#[serde(from = "(i64, i64, bool)", into = "(i64, i64, bool)")]
pub(super) struct Entrant {
    /// The first step.
    pub from: i64,
    /// The last step, or when the time for it was over.
    pub to: i64,
    pub is_done: bool,
}

impl From<(i64, i64, bool)> for Entrant {
    fn from((from, to, is_done): (i64, i64, bool)) -> Self {
        Self { from, to, is_done }
    }
}

impl From<Entrant> for (i64, i64, bool) {
    fn from(one: Entrant) -> Self {
        (one.from, one.to, one.is_done)
    }
}

impl Entrant {
    /// Whether this was on their way through the funnel.
    pub fn covers(self, time: i64) -> bool {
        self.from < time && time < self.to
    }
}

/// Everyone who entered a funnel, in lists of the same length.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct Entered {
    pub keys: Vec<(u64, u64)>,
    pub who: Vec<Entrant>,
    /// Only if they were asked for, as they need much more room.
    pub ids: Vec<String>,
}

/// The time in microseconds, the bits of its steps and exclusions, and its value.
type Found = (i64, u64, Vec<String>);

/// How many came to the first and the last step, by interval.
type Line = BTreeMap<usize, (u64, u64)>;

/// One actor: their id if it is needed, the time, the bits and the texts of each event,
/// and the breakdown value of the first or last one. With a [`Packing`], the times have the
/// bits in them and the second list is empty. ClickHouse keeps lists of numbers in
/// much less memory than lists of tuples. Without texts, that list is empty.
#[derive(Deserialize)]
struct Row(String, Vec<i64>, Vec<u64>, Vec<Vec<String>>, Vec<String>);

/// One value of a breakdown for one actor.
pub(super) struct Walked {
    pub value: Vec<String>,
    events: Vec<Event>,
}

/// An actor as ClickHouse gives them.
struct Actor {
    id: String,
    walked: Vec<Walked>,
    /// The uuid, session and window of each event.
    sessions: Vec<Vec<String>>,
}

/// Numbers of which the average and the median are wanted.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Times {
    sum: f64,
    count: u64,
    kept: Vec<f64>,
}

impl Times {
    fn add(&mut self, seconds: f64) {
        self.sum += seconds;
        self.count += 1;
        if self.kept.len() < SAMPLE {
            self.kept.push(seconds);
            return;
        }
        // Each number has the same chance to stay, and the result is always the same.
        let random = self
            .count
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left(31);
        let at = random.wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 16;
        if let Some(old) = self.kept.get_mut((at % self.count) as usize) {
            *old = seconds;
        }
    }

    fn append(&mut self, other: &Self) {
        self.sum += other.sum;
        self.count += other.count;
        self.kept.extend(&other.kept);
    }

    fn average(&self) -> Option<f64> {
        (self.count > 0).then(|| self.sum / self.count as f64)
    }

    fn median(&self) -> Option<f64> {
        median(&self.kept)
    }
}

fn median(list: &[f64]) -> Option<f64> {
    let mut sorted = list.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    let high = *sorted.get(middle)?;
    Some(match sorted.len() % 2 {
        0 => f64::midpoint(sorted[middle - 1], high),
        _ => high,
    })
}

/// The people with one value of the breakdown.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Group {
    counts: Vec<u64>,
    /// From the step before to this one.
    times: Vec<Times>,
}

impl Group {
    fn new(steps: usize) -> Self {
        Self {
            counts: vec![0; steps],
            times: vec![Times::default(); steps],
        }
    }

    fn add(&mut self, reached: &Reached) {
        for (step, count) in self.counts.iter_mut().enumerate() {
            *count += u64::from(reached.steps & (1 << step) != 0);
        }
        for (times, pair) in self.times.iter_mut().skip(1).zip(reached.times.windows(2)) {
            let seconds = (pair[1] - pair[0]) as f64 / MICROS;
            if seconds > 0.0 {
                times.add(seconds);
            }
        }
    }

    fn append(&mut self, other: &Self) {
        for (all, one) in self.counts.iter_mut().zip(&other.counts) {
            *all += one;
        }
        for (all, one) in self.times.iter_mut().zip(&other.times) {
            all.append(one);
        }
    }

    /// The most people in the last step first.
    fn order(&self, other: &Self) -> std::cmp::Ordering {
        other.counts.iter().rev().cmp(self.counts.iter().rev())
    }
}

/// What is counted for all actors.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Counted {
    groups: Vec<(Vec<String>, Group)>,
    /// For those who did all steps.
    totals: Times,
    /// For the chart of the time to convert, in seconds.
    seconds: Vec<f64>,
    /// How many came to the steps `from` and `to` in each interval.
    intervals: Vec<(Vec<String>, Line)>,
    #[serde(skip)]
    places: HashMap<Vec<String>, usize>,
}

impl Counted {
    /// The place of a value in the list.
    fn place(&mut self, value: Vec<String>) -> Result<usize, RunError> {
        let next = self.places.len();
        if let Some(place) = self.places.get(&value) {
            return Ok(*place);
        }
        if next >= MAX_VALUES {
            return Err(RunError::Limit(
                "The breakdown has too many values. Choose another property.",
            ));
        }
        self.places.insert(value, next);
        Ok(next)
    }

    fn add(&mut self, plan: &Plan, line: &[u8]) -> Result<(), RunError> {
        for one in plan.read(line)?.walked {
            if plan.show == Show::Trend {
                let entered = plan.entrances(&one);
                if entered.is_empty() {
                    continue;
                }
                let place = self.place(one.value.clone())?;
                if place == self.intervals.len() {
                    self.intervals.push((one.value, BTreeMap::new()));
                }
                for (interval, is_done) in entered {
                    let counts = self.intervals[place].1.entry(interval).or_default();
                    counts.0 += 1;
                    counts.1 += u64::from(is_done);
                }
                continue;
            }
            let Some(reached) = plan.reached(&one) else {
                continue;
            };
            if plan.show == Show::TimeToConvert {
                if let Some(seconds) = plan.seconds(&reached) {
                    self.seconds.push(seconds);
                }
                continue;
            }
            let place = self.place(one.value.clone())?;
            if place == self.groups.len() {
                self.groups.push((one.value, Group::new(plan.rules.count)));
            }
            self.groups[place].1.add(&reached);
            let last = 1 << (plan.rules.count - 1);
            if let ([start, .., end], true) = (&reached.times[..], reached.steps & last != 0) {
                self.totals.add((end - start) as f64 / MICROS);
            }
        }
        Ok(())
    }

    fn append(&mut self, other: Self) {
        self.groups.extend(other.groups);
        self.totals.append(&other.totals);
        self.seconds.extend(other.seconds);
        self.intervals.extend(other.intervals);
    }
}

impl Plan {
    /// The events of an actor for each value that counts for them.
    fn read(&self, line: &[u8]) -> Result<Actor, RunError> {
        let row: Row = serde_json::from_slice(line)
            .map_err(|error| RunError::Other(app_core::clickhouse::Error::Result(error)))?;
        let Row(id, times, bits, texts, value) = row;
        let texts = texts.into_iter().chain(iter::repeat(vec![]));
        let (times, bits) = match self.packing {
            Some(packing) => times.into_iter().map(|one| packing.unpack(one)).unzip(),
            None => (times, bits),
        };
        let events = times.into_iter().zip(bits).zip(texts);
        let mut events: Vec<Found> = events
            .map(|((time, bits), texts)| (time, bits, texts))
            .collect();
        events.sort_by_key(|(time, steps, _)| (*time, *steps));
        let mut sessions = vec![];
        if self.has_sessions {
            let texts = events.iter_mut().map(|event| &mut event.2);
            sessions = texts
                .map(|texts| texts.split_off(texts.len().saturating_sub(3)))
                .collect();
        }
        if self.drops_repeated() {
            let kept = without_repeated(&events);
            let mut own = kept.iter();
            events.retain(|_| own.next() == Some(&true));
            let mut own = kept.iter();
            sessions.retain(|_| own.next() == Some(&true));
        }
        let count = self.rules.count;
        let made = |(place, event): (usize, &Found), has_value| Event {
            time: event.0,
            steps: (event.1 & ((1 << count) - 1)) as u32,
            excludes: ((event.1 >> count) << 1) as u32,
            has_value,
            place,
        };
        let distinct = |step: Option<usize>| {
            let of_step = |event: &&Found| step.is_none_or(|step| event.1 & (1 << step) != 0);
            let values = events.iter().filter(of_step);
            values.map(|event| event.2.clone()).collect::<BTreeSet<_>>()
        };
        if self.width == 0 || matches!(self.attribution, Attribution::First | Attribution::Last) {
            let value = match value.is_empty() {
                true => vec![String::new(); self.width],
                false => value,
            };
            let events = events.iter().enumerate();
            let events = events.map(|event| made(event, true)).collect();
            return Ok(Actor {
                id,
                walked: vec![Walked { value, events }],
                sessions,
            });
        }
        let is_all = self.attribution == Attribution::All;
        let values = match self.attribution {
            // Any event can be the first step.
            Attribution::Step(step) if self.rules.order != StepOrder::Unordered => {
                let mut values = distinct(Some(step));
                if self.is_plain && events.iter().any(|event| event.1 & (1 << step) == 0) {
                    values.insert(vec![String::new(); self.width]);
                }
                values
            }
            _ => distinct(None),
        };
        let walked = values.into_iter().map(|value| {
            let own = events.iter().enumerate();
            let own = own.map(|event| made(event, event.1.2 == value));
            Walked {
                events: own.filter(|event| !is_all || event.has_value).collect(),
                value,
            }
        });
        Ok(Actor {
            id,
            walked: walked.collect(),
            sessions,
        })
    }

    /// PostHog leaves out the middle one of three equal events before it counts, to send
    /// less. In an unordered funnel this changes which first event is still in the window.
    fn drops_repeated(&self) -> bool {
        self.rules.order == StepOrder::Unordered && self.show != Show::Trend
    }

    pub fn reached(&self, one: &Walked) -> Option<Reached> {
        reached(&self.rules, &one.events)
    }

    pub fn entrances(&self, one: &Walked) -> BTreeMap<usize, bool> {
        let interval = |time| {
            let next = self.starts.partition_point(|start| *start <= time);
            next.saturating_sub(1)
        };
        entrances(&self.rules, (self.from, self.to), &one.events, interval)
    }

    /// The time from one step to the other.
    fn seconds(&self, reached: &Reached) -> Option<f64> {
        if reached.count <= self.to {
            return None;
        }
        let start = reached.times.get(self.from)?;
        let end = reached.times.get(self.to)?;
        Some((end - start) as f64 / MICROS)
    }

    /// The actor if they belong to the number, and the place of the event of the step.
    fn pick(&self, pick: Pick, one: &Walked) -> Option<(Someone, Option<usize>)> {
        let is_optional = |step: usize| self.rules.optional & (1 << step) != 0;
        let (step, reached) = match pick {
            Pick::Entrance(interval, is_done) => {
                let entrances = self.entrances(one);
                let found = entrances.get(&interval) == Some(&is_done);
                return found.then(|| (Someone::default(), None));
            }
            Pick::Did(step) => {
                let reached = self.reached(one)?;
                (reached.steps & (1 << step) != 0).then_some((step, reached))?
            }
            Pick::Left(step) => {
                let reached = self.reached(one)?;
                let before = (0..step).rev().find(|step| !is_optional(*step))?;
                let did = |step: usize| reached.steps & (1 << step) != 0;
                (did(before) && !did(step)).then_some((before, reached))?
            }
        };
        let mut someone = Someone::default();
        let mut place = None;
        if !is_optional(step) {
            let at = (0..step).filter(|step| !is_optional(*step)).count();
            someone.time = reached.times.get(at).copied();
            place = reached.places.get(at).copied();
            someone.before = at
                .checked_sub(1)
                .and_then(|at| reached.times.get(at).copied());
        }
        Some((someone, place))
    }

    pub fn window(&self) -> Duration {
        Duration::microseconds(self.rules.window)
    }
}

/// Which events stay: not those with the same step and value before and after them.
fn without_repeated(events: &[Found]) -> Vec<bool> {
    let is_same = |a: &Found, b: &Found| a.1 == b.1 && a.2 == b.2;
    let last = events.len().saturating_sub(1);
    let kept = events.iter().enumerate().map(|(at, event)| {
        if at == 0 || at == last || event.1.count_ones() > 1 {
            return true;
        }
        let (before, after) = (&events[at - 1], &events[at + 1]);
        let is_between = before.0 < event.0 && event.0 < after.0;
        !(is_between && is_same(event, before) && is_same(event, after))
    });
    kept.collect()
}

impl FunnelsQuery {
    fn filter(&self) -> FunnelsFilter {
        self.funnels_filter.clone().unwrap_or_default()
    }

    fn exclusions(&self) -> &[Exclusion] {
        let filter = self.funnels_filter.as_ref();
        filter
            .and_then(|filter| filter.exclusions.as_deref())
            .unwrap_or_default()
    }

    /// The expression that is counted instead of persons.
    pub fn aggregate_by(&self) -> Option<&str> {
        let by = self.funnels_filter.as_ref()?.aggregate_by.as_deref()?;
        let is_used = !by.is_empty() && by != "person_id" && self.group.is_none();
        is_used.then_some(by)
    }

    pub fn show(&self) -> Show {
        let filter = self.funnels_filter.as_ref();
        match filter.and_then(|filter| filter.funnel_viz_type.as_deref()) {
            Some("trends") => Show::Trend,
            Some("time_to_convert") => Show::TimeToConvert,
            _ => Show::Steps,
        }
    }

    fn compares(&self) -> bool {
        let compares = self.compare_filter.as_ref().and_then(|f| f.compare) == Some(true);
        let filter = self.funnels_filter.as_ref();
        compares && filter.and_then(|filter| filter.funnel_viz_type.as_deref()) != Some("flow")
    }

    /// How to read the events, without the intervals.
    pub fn plan(&self, width: usize) -> Result<Plan, ApiError> {
        let filter = self.filter();
        let count = self.series.len();
        if count < 2 {
            return Err(bad("Funnels require at least two steps."));
        }
        if count > 32 {
            return Err(bad("Funnels support up to 32 steps."));
        }
        let order = match filter.funnel_order_type.as_deref() {
            None | Some("ordered") => StepOrder::Ordered,
            Some("strict") => StepOrder::Strict,
            Some("unordered") => StepOrder::Unordered,
            Some(other) => return Err(bad(format!("There is no order `{other}` of steps."))),
        };
        let last = count as i64 - 1;
        let show = self.show();
        let (from, to) = (filter.funnel_from_step, filter.funnel_to_step);
        if from.is_some_and(|from| !(0..last).contains(&from)) {
            let message = format!("funnelFromStep must be between 0 and {}.", last - 1);
            return Err(bad(message));
        }
        if to.is_some_and(|to| !(1..=last).contains(&to)) {
            let message = format!("funnelToStep must be between 1 and {last}.");
            return Err(bad(message));
        }
        let (from, to) = (from.unwrap_or(0), to.unwrap_or(last));
        if from >= to {
            return Err(bad("funnelToStep must be greater than funnelFromStep."));
        }
        self.check_exclusions(order, last)?;
        let mut optional = 0;
        for (step, node) in self.series.iter().enumerate() {
            if node.optional_in_funnel == Some(true) {
                optional |= 1 << step;
            }
        }
        if optional != 0 && (show != Show::Steps || order == StepOrder::Unordered) {
            return Err(bad(
                "Optional steps need a funnel of steps in a sequential or strict order.",
            ));
        }
        if optional & 1 != 0 {
            return Err(bad("The first step of a funnel cannot be optional."));
        }
        for (step, pair) in self.series.windows(2).enumerate() {
            let is_same = pair[0].kind == pair[1].kind
                && pair[0].event == pair[1].event
                && pair[0].id == pair[1].id
                && pair[0].properties == pair[1].properties;
            if optional >> step & 0b11 == 0b01 && is_same && pair[0].kind != "GroupNode" {
                let message = "An optional step cannot be the same as the following required step.";
                return Err(bad(message));
            }
        }
        let attribution = match filter.breakdown_attribution_type.as_deref() {
            None | Some("first_touch") => Attribution::First,
            Some("last_touch") => Attribution::Last,
            Some("all_events") => Attribution::All,
            Some("step") => {
                let step = filter.breakdown_attribution_value.unwrap_or(0);
                if step >= count {
                    return Err(bad("The breakdown is by a step that does not exist."));
                }
                if order == StepOrder::Unordered && step != 0 && show == Show::Steps {
                    return Err(bad(
                        "Only the first step can be used for breakdown attribution in unordered funnels.",
                    ));
                }
                Attribution::Step(step)
            }
            Some(other) => return Err(bad(format!("There is no attribution `{other}`."))),
        };
        let unit = match filter.funnel_window_interval_unit.as_deref() {
            Some("second") => 1,
            Some("minute") => 60,
            Some("hour") => 3600,
            None | Some("day") => 86_400,
            Some("week") => 7 * 86_400,
            // Not of the calendar.
            Some("month") => 31 * 86_400,
            Some(other) => return Err(bad(format!("There is no unit `{other}` of time."))),
        };
        let size = filter.funnel_window_interval.filter(|size| *size != 0);
        let size = size.unwrap_or(14).clamp(0, 100_000_000_000 / unit);
        Ok(Plan {
            rules: Rules {
                count,
                order,
                window: size * unit * 1_000_000,
                optional,
                value_step: match attribution {
                    Attribution::Step(step) if width > 0 => Some(step),
                    _ => None,
                },
            },
            attribution,
            width,
            show,
            from: usize::try_from(from).unwrap_or_default(),
            to: usize::try_from(to).unwrap_or_default(),
            starts: vec![],
            has_sessions: false,
            is_plain: false,
            packing: None,
        })
    }

    fn plan_by(&self, by: Option<&By>) -> Result<Plan, ApiError> {
        let mut plan = self.plan(width(by))?;
        plan.is_plain = by.is_some_and(|by| !by.breakdown.is_multiple);
        Ok(plan)
    }

    /// How many bits an event has: one for each step, and one for each step after the first
    /// if there are exclusions.
    fn bits(&self) -> usize {
        let steps = self.series.len();
        match self.exclusions().is_empty() {
            true => steps,
            false => 2 * steps - 1,
        }
    }

    fn packing(&self, range: &Range) -> Option<Packing> {
        let (base, end) = (range.start(), range.end());
        Packing::new(base.timestamp_micros(), end.timestamp_micros(), self.bits())
    }

    fn check_exclusions(&self, order: StepOrder, last: i64) -> Result<(), ApiError> {
        for exclusion in self.exclusions() {
            let (from, to) = (exclusion.from, exclusion.to);
            if order == StepOrder::Unordered && (from != 0 || to != last) {
                return Err(bad(
                    "Partial exclusions are not allowed in unordered funnels.",
                ));
            }
            if from >= to || from < 0 || to > last {
                return Err(bad(
                    "The steps of an exclusion are not valid. Its end must come after its start, and both must be steps of the funnel.",
                ));
            }
            let (from, to) = (from as usize, to as usize);
            // An event that is a step cannot also rule it out.
            let is_step = self.series[from..=to].iter().any(|node| {
                let own = &exclusion.node;
                let is_event = node.kind == "EventsNode" && own.kind.contains("Event");
                let is_action = node.kind == "ActionsNode" && own.kind.contains("Action");
                let id = super::nodes::id;
                let is_same = (is_event && node.event == own.event)
                    || (is_action && id(&node.id) == id(&own.id));
                let filters = |node: &Node| node.properties.as_array().cloned().unwrap_or_default();
                let (step, other) = (filters(node), filters(own));
                is_same && other.iter().all(|filter| step.contains(filter))
            });
            if is_step {
                return Err(bad(
                    "Exclusion steps cannot contain an event that's part of funnel steps.",
                ));
            }
        }
        Ok(())
    }
}

/// Which people of a funnel are wanted.
#[derive(Debug, Clone, Copy)]
enum Pick {
    Did(usize),
    /// Those who did the step before this one, but not this one.
    Left(usize),
    /// Those who entered in this interval, and whether they came to the last step.
    Entrance(usize, bool),
}

/// Leaves out events that belong to nobody, such as those without a session.
pub(super) fn known_actor(actor: &Expr) -> Vec<Expr> {
    if actor.to_string() == field(["person_id"]).to_string() {
        return vec![];
    }
    let text = call("toString", [actor.clone()]);
    vec![
        compare(CompareOp::NotEq, actor.clone(), null()),
        compare(CompareOp::NotEq, text, ""),
    ]
}

/// The breakdown of a funnel, which has its own rules for them.
pub(super) struct By {
    breakdown: Breakdown,
    parts: Vec<Part>,
    /// The name of the only cohort.
    only: Option<String>,
}

impl Insight<'_> {
    pub async fn funnels(&self, node: &Value) -> Result<QueryResponse, ApiError> {
        let query: FunnelsQuery = read(node)?;
        let by = self.funnel_breakdown(&query)?;
        let (range, previous) = self.funnel_ranges(&query).await?;
        let mut plan = query.plan_by(by.as_ref())?;
        let current = self.count_funnel(&query, &mut plan, by.as_ref(), &range);
        let (current, mut made) = current.await?;
        let mut more = serde_json::Map::new();
        more.insert("resolved_date_range".into(), resolved(&range));
        let results = if query.compares() {
            let starts = std::mem::take(&mut plan.starts);
            let old = self.count_funnel(&query, &mut plan, by.as_ref(), &previous);
            let (old, more) = old.await?;
            made = Made::all([made, more]);
            let old_starts = std::mem::replace(&mut plan.starts, starts);
            match query.show() {
                Show::Steps => self.compared_steps(&query, &plan, by.as_ref(), current, old),
                Show::TimeToConvert => {
                    let edges = edges(&[&current.seconds, &old.seconds], &query);
                    let both = [("current", &current), ("previous", &old)];
                    let both = both.map(|(name, counted)| {
                        // As in PostHog, no chart if nobody came through.
                        let edges = edges.clone().unwrap_or_default();
                        let mut one = histogram(&counted.seconds, &edges);
                        one["compare_label"] = name.into();
                        one
                    });
                    both.into_iter().collect()
                }
                Show::Trend => {
                    let mut all = vec![];
                    let own = self.funnel_trend(&query, &plan, by.as_ref(), current, &range)?;
                    all.extend(own.into_iter().map(|one| labelled(one, "current")));
                    plan.starts = old_starts;
                    let own = self.funnel_trend(&query, &plan, by.as_ref(), old, &previous)?;
                    all.extend(own.into_iter().map(|one| labelled(one, "previous")));
                    all.into()
                }
            }
        } else {
            match query.show() {
                Show::Steps => {
                    let median = json!(current.totals.median());
                    more.insert("total_median_conversion_time".into(), median);
                    let groups = self.funnel_steps(&query, &plan, by.as_ref(), current);
                    match by {
                        Some(_) => groups.into(),
                        None => groups.into_iter().next().unwrap_or_else(|| json!([])),
                    }
                }
                Show::TimeToConvert => {
                    let edges = edges(&[&current.seconds], &query);
                    histogram(&current.seconds, &edges.unwrap_or_else(|| vec![0, 60]))
                }
                Show::Trend => self
                    .funnel_trend(&query, &plan, by.as_ref(), current, &range)?
                    .into(),
            }
        };
        let mut response = made.response(results);
        response.more = more;
        Ok(response)
    }

    /// The range, and the one to compare it with.
    pub(super) async fn funnel_ranges(
        &self,
        query: &FunnelsQuery,
    ) -> Result<(Range, Range), ApiError> {
        let input = query.date_range.clone().unwrap_or_default();
        let interval = query.interval.unwrap_or_default();
        // All events, as in PostHog.
        let range = self.range(&input, interval, &[]).await?;
        let to = query.compare_filter.as_ref();
        let to = to.and_then(|filter| filter.compare_to.as_deref());
        let friendly = self.setting("human_friendly_comparison_periods") == &Value::Bool(true);
        let previous = range.compared(&input, to, friendly, false).map_err(bad)?;
        Ok((range, previous))
    }

    pub(super) fn funnel_breakdown(&self, query: &FunnelsQuery) -> Result<Option<By>, ApiError> {
        let input = query.breakdown_filter.as_ref();
        let breakdown = Breakdown::for_funnel(input, self.target).map_err(hogql)?;
        let Some(breakdown) = breakdown else {
            return Ok(None);
        };
        let mut only = None;
        let mut parts = vec![Part { cohort: None }];
        if let Kind::Cohorts(ids) = &breakdown.kind {
            let part = |id| Part { cohort: Some(id) };
            parts = ids.iter().copied().map(part).collect();
            if let [id] = ids[..]
                && id != 0
            {
                only = Some(breakdown.label(&[id.to_string()], self.target));
                parts.push(part(NOT_IN));
            }
            if parts.len() > 50 {
                return Err(bad("The breakdown has too many cohorts. Remove some."));
            }
        }
        Ok(Some(By {
            breakdown,
            parts,
            only,
        }))
    }

    /// What one actor of the funnel is.
    pub(super) fn funnel_actor(&self, query: &FunnelsQuery) -> Result<Expr, Error> {
        match query.aggregate_by() {
            Some(by) => super::breakdown::written(by),
            None => Ok(self.actor(query.group)),
        }
    }

    fn step(&self, node: &Node, range: &Range) -> Result<Expr, Error> {
        if node.kind == "GroupNode" {
            if node.operator.as_deref().is_some_and(|op| op != "OR") {
                return Err(wrong("Groups of events can only be combined with OR."));
            }
            let nodes = node.nodes.iter().map(|node| self.step(node, range));
            let mut all = vec![or(nodes.collect::<Result<Vec<_>, _>>()?)];
            all.extend(node.filters(self.target)?);
            return Ok(and(all));
        }
        if !node.exists(self.target) {
            return Err(wrong("An action of the funnel does not exist any more."));
        }
        let mut node = node.clone();
        // An exclusion has a kind of its own.
        if let Some(kind) = node.kind.strip_prefix("FunnelExclusion") {
            node.kind = kind.to_owned();
        }
        let which: Vec<Expr> = node.which(self.target)?.into_iter().collect();
        let filters = node.filters(self.target)?;
        let mut all: Vec<Expr> = which.iter().chain(&filters).cloned().collect();
        let first = match node.math() {
            "first_time_for_user" => Some((which, filters)),
            "first_time_for_user_with_filters" => Some((all.clone(), vec![])),
            _ => None,
        };
        if let Some((which, filters)) = first {
            let uuid = field(["uuid"]).named("uuid");
            let events = self.first_events(range, which, filters, self.actor(None), [uuid]);
            let ids = select([field(["uuid"])]).from_query(events, "firsts");
            all.push(compare(CompareOp::In, field(["uuid"]), ids.build()));
        }
        Ok(and(all))
    }

    /// One row for each actor, see [`Row`].
    fn funnel_events(
        &self,
        query: &FunnelsQuery,
        plan: &Plan,
        by: Option<&By>,
        part: Part,
        range: &Range,
        wanted: Wanted<'_>,
    ) -> Result<Query, Error> {
        let time = || field(["timestamp"]);
        let actor = self.funnel_actor(query)?;
        let mut all = vec![
            compare(CompareOp::GtEq, time(), range.start()),
            compare(CompareOp::LtEq, time(), range.end()),
        ];
        all.extend(range.gaps(&time()));
        all.extend(self.shared_filters(&query.properties, query.filter_test_accounts)?);
        all.extend(known_actor(&actor));
        if let Some(only) = wanted.only {
            let only = only.iter().map(|id| id.as_str().into());
            all.push(is_in(call("toString", [actor.clone()]), only));
        }
        match part.cohort {
            None | Some(0) => {}
            Some(NOT_IN) => {
                let ids = by.map(|by| &by.parts[0]).and_then(|part| part.cohort);
                let id = ids.unwrap_or_default();
                all.push(compare(CompareOp::NotInCohort, field(["person_id"]), id));
            }
            Some(id) => all.push(compare(CompareOp::InCohort, field(["person_id"]), id)),
        }
        // A bit for each step, and after them for each step with exclusions.
        let mut bits = vec![];
        for node in &query.series {
            bits.push(self.step(node, range)?);
        }
        for step in 1..query.series.len() as i64 {
            let own = query.exclusions().iter();
            let own = own.filter(|exclusion| exclusion.from < step && step <= exclusion.to);
            let own: Result<Vec<_>, _> = own.map(|one| self.step(&one.node, range)).collect();
            let own = own?;
            bits.push(match own.is_empty() {
                true => false.into(),
                false => or(own),
            });
        }
        bits.truncate(query.bits());
        let mask = bits.iter().enumerate().map(|(bit, condition)| {
            call("if", [condition.clone(), (1i64 << bit).into(), 0i64.into()])
        });
        let mask = mask.reduce(|all, bit| arithmetic(ArithmeticOp::Add, all, bit));
        let starts = match plan.rules.order {
            StepOrder::Unordered => or(bits[..query.series.len()].iter().cloned()),
            _ => bits[0].clone(),
        };
        if plan.rules.order != StepOrder::Strict {
            all.push(or(bits));
        }
        let values = by.map(|by| &by.breakdown).filter(|_| plan.width > 0);
        let values = values.map(Breakdown::plain_values);
        let none = || call("splitByChar", [",".into(), "".into()]);
        let (own, one) = match (values, plan.attribution) {
            (None, _) => (None, call("any", [none()])),
            (Some(values), attribution @ (Attribution::First | Attribution::Last)) => {
                let is_list = by.is_some_and(|by| by.breakdown.is_multiple);
                let filled = compare(CompareOp::NotEq, field(["x"]), "");
                let filled = call("arrayExists", [lambda(["x"], filled), values.clone()]);
                let name = match attribution {
                    Attribution::First => "argMinIf",
                    _ => "argMaxIf",
                };
                let filled = if is_list { filled } else { true.into() };
                // To know which events are equal.
                let own = plan.drops_repeated().then(|| values.clone());
                (own, call(name, [values, time(), filled]))
            }
            (Some(values), _) => (Some(values), call("any", [none()])),
        };
        let id = match wanted.ids {
            true => call("toString", [actor.clone()]),
            false => "".into(),
        };
        let own = match plan.has_sessions {
            true => {
                let texts = ["uuid", "$session_id", "$window_id"];
                let texts = texts.map(|name| {
                    let text = call("toString", [field([name])]);
                    call("ifNull", [text, "".into()])
                });
                Some(match own {
                    Some(own) => call("arrayConcat", [own, array(texts)]),
                    None => array(texts),
                })
            }
            false => own,
        };
        let list = |of: Expr| call("groupArray", [of]);
        let mask = mask.unwrap_or_else(|| 0i64.into());
        let micros = call("toUnixTimestamp64Micro", [time()]);
        let (times, bits) = match plan.packing {
            Some(Packing { base, bits }) => {
                let since = arithmetic(ArithmeticOp::Sub, micros, base);
                let moved = arithmetic(ArithmeticOp::Mul, since, 1i64 << bits);
                let packed = arithmetic(ArithmeticOp::Add, moved, mask);
                (list(packed), array([]))
            }
            None => (list(micros), list(mask)),
        };
        let columns = [
            id.named("actor"),
            times.named("times"),
            bits.named("bits"),
            own.map_or_else(|| array([]), list).named("texts"),
            one.named("value"),
        ];
        Ok(select(columns)
            .from("events")
            .filter(and(all))
            .group_by([actor])
            .having(compare(CompareOp::Gt, call("countIf", [starts]), 0i64))
            .build())
    }

    async fn count_funnel(
        &self,
        query: &FunnelsQuery,
        plan: &mut Plan,
        by: Option<&By>,
        range: &Range,
    ) -> Result<(Counted, Made), ApiError> {
        if plan.show == Show::Trend {
            let buckets = range.buckets().map_err(bad)?;
            let start = |bucket: &Bucket| range.moment(bucket.start).timestamp_micros();
            plan.starts = buckets.iter().map(start).collect();
        }
        plan.packing = query.packing(range);
        let everyone = [Part { cohort: None }];
        let parts = by.map_or(&everyone[..], |by| &by.parts);
        let mut jobs = vec![];
        for part in parts {
            let events = self.funnel_events(query, plan, by, *part, range, Wanted::default());
            jobs.push(self.count_part(events.map_err(hogql)?, plan.clone(), *part, range));
        }
        let done: Vec<_> = stream::iter(jobs).buffered(2).try_collect().await?;
        let made = Made::all(done.iter().map(|(_, made)| *made));
        let mut all = Counted::default();
        for (counted, _) in done {
            all.append(counted);
        }
        Ok((all, made))
    }

    async fn count_part(
        &self,
        events: Query,
        plan: Plan,
        part: Part,
        range: &Range,
    ) -> Result<(Counted, Made), ApiError> {
        let rules = format!("{plan:?}");
        let add = move |all: &mut Counted, line: &[u8]| all.add(&plan, line);
        let (mut counted, made) = self.fold(&events, self.age(range), rules, add).await?;
        if let Some(id) = part.cohort {
            for (value, _) in &mut counted.groups {
                *value = vec![id.to_string()];
            }
            for (value, _) in &mut counted.intervals {
                *value = vec![id.to_string()];
            }
        }
        Ok((counted, made))
    }

    /// The actors behind a number, sorted by their id. `only` some of them, or all.
    pub(super) async fn funnel_people(
        &self,
        query: &FunnelsQuery,
        point: &DataPoint,
        only: Option<&[String]>,
    ) -> Result<Vec<Someone>, ApiError> {
        let mut by = match point.funnel_step_breakdown {
            // Everyone, whatever their value is.
            Value::Null => None,
            _ => self.funnel_breakdown(query)?,
        };
        let texts = |value: &Value| -> Vec<String> {
            let text = |value: &Value| match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            match value {
                Value::Array(list) => list.iter().map(text).collect(),
                one => vec![text(one)],
            }
        };
        let wanted = texts(&point.funnel_step_breakdown);
        let mut part = Part { cohort: None };
        if let Some(by) = &mut by
            && let Kind::Cohorts(_) = by.breakdown.kind
        {
            let id = wanted[0].parse::<i64>().ok();
            let id = id.or((wanted[0] == "all").then_some(0));
            let known = by.parts.iter().find(|part| part.cohort == id);
            part = *known.ok_or_else(|| bad("The breakdown does not have this cohort."))?;
        }
        let (range, previous) = self.funnel_ranges(query).await?;
        let range = if point.is_previous() { previous } else { range };
        let mut plan = query.plan_by(by.as_ref())?;
        plan.has_sessions = only.is_some();
        plan.packing = query.packing(&range);
        let pick = if plan.show == Show::Trend {
            let day = json!(point.funnel_trends_entrance_period_start);
            let start = self.point_start(&day, &range)?;
            let buckets = range.buckets().map_err(bad)?;
            let moment = |bucket: &Bucket| range.moment(bucket.start).timestamp_micros();
            plan.starts = buckets.iter().map(moment).collect();
            let interval = buckets.iter().position(|bucket| bucket.start == start);
            let interval = interval.ok_or_else(|| bad("The funnel does not have this day."))?;
            Pick::Entrance(interval, point.funnel_trends_drop_off != Some(true))
        } else {
            let count = plan.rules.count;
            let step = point.funnel_step.ok_or_else(|| {
                bad("Choose a step: 1 for who did the first one, -2 for who left after it.")
            })?;
            let place = usize::try_from(step.unsigned_abs()).unwrap_or(usize::MAX);
            match step {
                1.. if place <= count => Pick::Did(place - 1),
                ..=-2 if place <= count => Pick::Left(place - 1),
                _ => return Err(bad("The funnel does not have this step.")),
            }
        };
        let is_property = plan.width > 0;
        let breakdown = by.as_ref().map(|by| by.breakdown.clone());
        let who = Wanted { ids: true, only };
        let events = self.funnel_events(query, &plan, by.as_ref(), part, &range, who);
        let rules = format!("{plan:?} {pick:?} {wanted:?}");
        let add = move |all: &mut Vec<Someone>, line: &[u8]| {
            let actor = plan.read(line)?;
            let found = actor.walked.iter().find_map(|one| {
                let is_wanted = !is_property
                    || breakdown
                        .as_ref()
                        .is_some_and(|breakdown| texts(&breakdown.result(&one.value)) == wanted);
                is_wanted.then(|| plan.pick(pick, one)).flatten()
            });
            if let Some((mut someone, place)) = found {
                someone.id = actor.id;
                let mut sessions = actor.sessions;
                if let Some(place) = place.filter(|place| *place < sessions.len()) {
                    someone.event = sessions.swap_remove(place);
                }
                all.push(someone);
            }
            Ok(())
        };
        let age = self.age(&range);
        let folded = self.fold(&events.map_err(hogql)?, age, rules, add).await?;
        let mut people = folded.0;
        people.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(people)
    }

    pub(super) fn funnel_who(&self, query: &FunnelsQuery) -> Who {
        match query.aggregate_by() {
            Some("properties.$session_id") => Who::Session,
            Some(_) => Who::Other,
            None => self.who(query.group),
        }
    }

    /// Who entered the funnel, whatever their breakdown is, and who came to the last step.
    pub(super) async fn funnel_entrants(
        &self,
        query: &FunnelsQuery,
        wants_ids: bool,
    ) -> Result<(Entered, Range, Made), ApiError> {
        let mut query = query.clone();
        query.breakdown_filter = None;
        if let Some(filter) = &mut query.funnels_filter {
            filter.funnel_viz_type = None;
        }
        let (range, _) = self.funnel_ranges(&query).await?;
        let plan = query.plan(0)?;
        let wanted = Wanted {
            ids: true,
            only: None,
        };
        let everyone = Part { cohort: None };
        let events = self.funnel_events(&query, &plan, None, everyone, &range, wanted);
        let events = events.map_err(hogql)?;
        let rules = format!("entrants {wants_ids} {plan:?}");
        let add = move |all: &mut Entered, line: &[u8]| {
            let actor = plan.read(line)?;
            let reached = actor.walked.iter().find_map(|one| plan.reached(one));
            let Some((reached, from)) = reached.and_then(|reached| {
                let from = *reached.times.first()?;
                Some((reached, from))
            }) else {
                return Ok(());
            };
            let is_done = reached.steps & (1 << (plan.rules.count - 1)) != 0;
            let last = reached.times.last().copied().unwrap_or(from);
            let to = if is_done {
                last
            } else {
                from + plan.rules.window
            };
            all.keys.push(super::correlation::key(&actor.id));
            all.who.push(Entrant { from, to, is_done });
            if wants_ids {
                all.ids.push(actor.id);
            }
            Ok(())
        };
        let (all, made) = self.fold(&events, self.age(&range), rules, add).await?;
        Ok((all, range, made))
    }

    /// The breakdown of a result, and its underlying value.
    fn funnel_value(&self, by: &By, value: &[String]) -> (Value, Value) {
        let id = value.first().and_then(|id| id.parse::<i64>().ok());
        match (&by.breakdown.kind, id) {
            (Kind::Cohorts(_), Some(NOT_IN)) => {
                let name = by.only.as_deref().unwrap_or("cohort");
                (format!("Not in {name}").into(), NOT_IN.into())
            }
            (Kind::Cohorts(_), Some(0)) => ("all users".into(), 0.into()),
            (Kind::Cohorts(_), id) => {
                let name = by.breakdown.label(value, self.target);
                (name.into(), json!(id))
            }
            _ if value == [OTHER] => {
                let other = match by.breakdown.is_multiple {
                    true => json!([OTHER]),
                    false => OTHER.into(),
                };
                (other.clone(), other)
            }
            _ => {
                let value = by.breakdown.result(value);
                (value.clone(), value)
            }
        }
    }

    /// A list of steps for each value of the breakdown.
    fn funnel_steps(
        &self,
        query: &FunnelsQuery,
        plan: &Plan,
        by: Option<&By>,
        counted: Counted,
    ) -> Vec<Value> {
        let mut groups = counted.groups;
        let order = |a: &(Vec<String>, Group), b: &(Vec<String>, Group)| {
            a.1.order(&b.1).then_with(|| a.0.cmp(&b.0))
        };
        groups.sort_by(order);
        if let Some(by) = by {
            let is_cohort = matches!(by.breakdown.kind, Kind::Cohorts(_));
            if !is_cohort && groups.len() > by.breakdown.limit {
                let mut other = Group::new(plan.rules.count);
                for (_, group) in groups.drain(by.breakdown.limit..) {
                    other.append(&group);
                }
                groups.push((vec![OTHER.to_owned()], other));
            }
            let not_in = NOT_IN.to_string();
            if by.only.is_some() && !groups.iter().any(|(value, _)| value[0] == not_in) {
                groups.push((vec![not_in], Group::new(plan.rules.count)));
            }
            groups.sort_by(order);
        }
        let groups = groups.iter().map(|(value, group)| {
            let value = by.map(|by| self.funnel_value(by, value));
            let steps = query.series.iter().enumerate().map(|(step, node)| {
                let times = &group.times[step];
                let mut one = match plan.rules.order {
                    StepOrder::Unordered => {
                        let more = if step == 0 { "" } else { "s" };
                        let name = format!("Completed {} step{more}", step + 1);
                        json!({"name": name, "custom_name": null})
                    }
                    _ => json!({
                        "name": node.event_name(self.target), "custom_name": node.custom_name,
                    }),
                };
                one["order"] = step.into();
                one["people"] = json!([]);
                one["count"] = group.counts[step].into();
                one["average_conversion_time"] = json!(times.average());
                one["median_conversion_time"] = json!(times.median());
                if let Some((name, value)) = &value {
                    one["breakdown"] = name.clone();
                    one["breakdown_value"] = value.clone();
                }
                one
            });
            steps.collect()
        });
        groups.collect()
    }

    /// Both ranges have the same values, so that each has a bar to compare with.
    fn compared_steps(
        &self,
        query: &FunnelsQuery,
        plan: &Plan,
        by: Option<&By>,
        current: Counted,
        previous: Counted,
    ) -> Value {
        let current = self.funnel_steps(query, plan, by, current);
        let previous = self.funnel_steps(query, plan, by, previous);
        let key = |group: &Value| group[0]["breakdown_value"].clone();
        let mut order: Vec<&Value> = current.iter().collect();
        let known: Vec<Value> = current.iter().map(key).collect();
        order.extend(previous.iter().filter(|group| !known.contains(&key(group))));
        let mut all = vec![];
        for (label, own) in [("current", &current), ("previous", &previous)] {
            for like in &order {
                let mut group = match own.iter().find(|group| key(group) == key(like)) {
                    Some(group) => group.clone(),
                    None => empty((*like).clone()),
                };
                for step in group.as_array_mut().into_iter().flatten() {
                    step["compare_label"] = label.into();
                }
                all.push(group);
            }
        }
        match by {
            Some(_) => all.into(),
            None => {
                let steps = all.into_iter().filter_map(|group| match group {
                    Value::Array(steps) => Some(steps),
                    _ => None,
                });
                steps.flatten().collect()
            }
        }
    }

    fn funnel_trend(
        &self,
        query: &FunnelsQuery,
        plan: &Plan,
        by: Option<&By>,
        counted: Counted,
        range: &Range,
    ) -> Result<Vec<Value>, ApiError> {
        let mut lines = counted.intervals;
        match by {
            None if lines.is_empty() => lines.push((vec![], BTreeMap::new())),
            None => {}
            Some(by) => {
                let size = |line: &Line| -> u64 { line.values().map(|(from, _)| from).sum() };
                lines.sort_by_cached_key(|(value, line)| {
                    (
                        std::cmp::Reverse(size(line)),
                        std::cmp::Reverse(value.clone()),
                    )
                });
                lines.truncate(by.breakdown.limit);
                let not_in = NOT_IN.to_string();
                if by.only.is_some() && !lines.iter().any(|(value, _)| value[0] == not_in) {
                    lines.push((vec![not_in], BTreeMap::new()));
                }
                lines.sort_by(|a, b| a.0.cmp(&b.0));
            }
        }
        let filter = query.funnels_filter.as_ref();
        let hides = filter.and_then(|f| f.hide_incomplete_conversion_window_periods) == Some(true);
        let latest = range.clock.now - plan.window();
        let latest = latest.with_timezone(&range.clock.timezone).naive_local();
        let buckets = range.buckets().map_err(bad)?;
        let shown: Vec<(usize, Bucket)> = buckets
            .into_iter()
            .enumerate()
            .filter(|(_, bucket)| !hides || range.interval.shift(bucket.start, 1) <= latest)
            .collect();
        let days: Vec<_> = shown.iter().map(|(_, bucket)| range.day(bucket)).collect();
        let labels: Vec<_> = shown
            .iter()
            .map(|(_, bucket)| range.label(bucket))
            .collect();
        let lines = lines.into_iter().map(|(value, line)| {
            let counts = shown.iter().map(|(at, _)| line.get(at).copied());
            let counts: Vec<(u64, u64)> = counts.map(Option::unwrap_or_default).collect();
            let rates = counts.iter().map(|(from, to)| match from {
                0 => 0.into(),
                // A half goes to the even number, as in ClickHouse.
                _ => {
                    let percent = *to as f64 / *from as f64 * 100.0;
                    super::json_number((percent * 100.0).round_ties_even() / 100.0)
                }
            });
            let mut one = json!({
                "count": shown.len(), "data": rates.collect::<Vec<_>>(), "days": days,
                "labels": labels,
                "reached_from_step_count": counts.iter().map(|(from, _)| from).collect::<Vec<_>>(),
                "reached_to_step_count": counts.iter().map(|(_, to)| to).collect::<Vec<_>>(),
            });
            if let Some(by) = by {
                one["breakdown_value"] = self.funnel_value(by, &value).0;
            }
            one
        });
        Ok(lines.collect())
    }
}

pub(super) fn width(by: Option<&By>) -> usize {
    by.map_or(0, |by| by.breakdown.parts().len())
}

fn labelled(mut one: Value, label: &str) -> Value {
    one["compare_label"] = label.into();
    one
}

fn empty(mut group: Value) -> Value {
    for step in group.as_array_mut().into_iter().flatten() {
        step["count"] = 0.into();
        step["average_conversion_time"] = Value::Null;
        step["median_conversion_time"] = Value::Null;
    }
    group
}

/// The starts of the bins for all these numbers. `None` if there are no numbers.
fn edges(lists: &[&Vec<f64>], query: &FunnelsQuery) -> Option<Vec<i64>> {
    let all = || lists.iter().copied().flatten().copied();
    let count = all().count();
    let low = all().min_by(f64::total_cmp)?.floor();
    let high = all().max_by(f64::total_cmp)?.ceil();
    let wanted = query.funnels_filter.as_ref();
    let bins = match wanted.and_then(|filter| filter.bin_count) {
        Some(bins) => bins.clamp(1, 90) as f64,
        // Whole roots must not become a little more by rounding.
        None => ((count as f64).cbrt() - 1e-9).ceil().clamp(1.0, 60.0),
    };
    let width = ((high - low) / bins).ceil();
    let width = if width > 0.0 { width } else { 60.0 };
    let edge = |index: i64| (low + index as f64 * width) as i64;
    Some((0..=bins as i64).map(edge).collect())
}

fn histogram(seconds: &[f64], edges: &[i64]) -> Value {
    let mut bins: Vec<(i64, u64)> = edges.iter().map(|edge| (*edge, 0)).collect();
    for number in seconds {
        let after = edges.partition_point(|edge| *edge as f64 <= *number);
        if let Some((_, count)) = after.checked_sub(1).and_then(|at| bins.get_mut(at)) {
            *count += 1;
        }
    }
    // As in PostHog: 0 if nobody came through, and null if there is no chart at all.
    let average = seconds.iter().sum::<f64>() / seconds.len().max(1) as f64;
    let average = (!edges.is_empty()).then_some(average);
    json!({
        "bins": bins, "average_conversion_time": average,
        "median_conversion_time": median(seconds),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medians() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 2.0, 3.0]), Some(2.5));
        let mut times = Times::default();
        for n in 0..100_000 {
            times.add(f64::from(n));
        }
        assert_eq!(times.average(), Some(49_999.5));
        assert_eq!(times.kept.len(), SAMPLE);
        let middle = times.median().unwrap_or_default();
        assert!((middle - 50_000.0).abs() < 2_500.0, "{middle}");
    }

    #[test]
    fn packed_events() {
        let day = 86_400_000_000;
        let base = 1_750_000_000_000_000;
        let packing = Packing::new(base, base + 180 * day, 18).unwrap();
        for (time, bits) in [(0, 0), (1, 1), (180 * day, (1 << 18) - 1)] {
            let packed = time * (1 << 18) + bits;
            assert_eq!(packing.unpack(packed), (base + time, bits as u64));
        }
        // 180 days are 44 bits, and one more than the sign stays free.
        assert_eq!(Packing::new(base, base + 180 * day, 19), None);
        assert!(Packing::new(base, base - 1, 62).is_some());
    }

    #[test]
    fn repeated_events() {
        let event = |time: i64, bits: u64, value: &str| (time, bits, vec![value.to_owned()]);
        let kept = |events: &[Found]| -> String {
            let kept = without_repeated(events).into_iter();
            kept.map(|stays| if stays { '+' } else { '-' }).collect()
        };
        assert_eq!(kept(&[]), "");
        let same: Vec<_> = (0..5).map(|time| event(time, 1, "")).collect();
        assert_eq!(kept(&same), "+---+");
        // Another step, two steps at once, another value, and the same time.
        for (time, bits, value) in [(2, 2, ""), (2, 3, ""), (2, 1, "x"), (1, 1, "")] {
            let mut events = same[..4].to_vec();
            events[2] = event(time, bits, value);
            assert_eq!(kept(&events), "++++", "{time} {bits} {value}");
        }
        let both: Vec<_> = (0..3).map(|time| event(time, 3, "")).collect();
        assert_eq!(kept(&both), "+++");
    }

    #[test]
    fn bins() {
        let query = |count: Value| -> FunnelsQuery {
            serde_json::from_value(json!({"funnelsFilter": {"binCount": count}}))
                .unwrap_or_default()
        };
        let list = vec![10.5, 20.0, 70.2];
        assert_eq!(edges(&[&vec![]], &query(Value::Null)), None);
        // The cube root of 3 becomes 2 bins from 10 to 71.
        let own = edges(&[&list], &query(Value::Null)).unwrap_or_default();
        assert_eq!(own, [10, 41, 72]);
        assert_eq!(
            histogram(&list, &own)["bins"],
            json!([[10, 2], [41, 1], [72, 0]])
        );
        let twenty_seven = vec![5.0; 27];
        let own = edges(&[&twenty_seven], &query(Value::Null));
        assert_eq!(own, Some(vec![5, 65, 125, 185]));
        assert_eq!(edges(&[&list], &query(json!(1))), Some(vec![10, 71]));
        assert_eq!(
            histogram(&[], &[0, 60])["average_conversion_time"],
            json!(0.0)
        );
        assert_eq!(histogram(&[], &[])["average_conversion_time"], Value::Null);
    }
}
