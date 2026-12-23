//! Finds how far one person or group came in a funnel.
//!
//! ClickHouse gives the events of each, and this goes through them in the order of
//! their times. The rules are those of PostHog, also where they are surprising.

use std::collections::{BTreeMap, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepOrder {
    Ordered,
    /// No other event in between.
    Strict,
    Unordered,
}

/// Steps are counted from 0 here.
#[derive(Debug, Clone)]
pub(super) struct Rules {
    pub count: usize,
    pub order: StepOrder,
    /// Microseconds from the first to the last step.
    pub window: i64,
    /// A bit for each step that may be missing.
    pub optional: u32,
    /// The event of this step must have the value of the breakdown.
    pub value_step: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Event {
    /// Microseconds.
    pub time: i64,
    /// A bit for each step that it can be.
    pub steps: u32,
    /// A bit for each step that cannot follow it.
    pub excludes: u32,
    pub has_value: bool,
    /// Its place among all events of the actor.
    pub place: usize,
}

/// How far someone came.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Reached {
    /// A bit for each step.
    pub steps: u32,
    /// Without optional ones.
    pub count: usize,
    /// When each of them was, in microseconds.
    pub times: Vec<i64>,
    /// The places of these events.
    pub places: Vec<usize>,
}

fn bits(mask: u32) -> impl DoubleEndedIterator<Item = usize> {
    (0..32).filter(move |step| mask & (1 << step) != 0)
}

/// The furthest that someone came to a step.
#[derive(Debug, Clone, Default)]
struct Entry {
    /// The time of the first step.
    start: i64,
    excluded: bool,
    times: Vec<i64>,
    places: Vec<usize>,
    steps: u32,
}

struct Walk<'a> {
    rules: &'a Rules,
    /// `entries[n]` is for those who did `n` steps.
    entries: Vec<Option<Entry>>,
    furthest: Option<(usize, Entry)>,
}

impl Walk<'_> {
    fn is_optional(&self, step: usize) -> bool {
        self.rules.optional & (1 << step) != 0
    }

    /// The closest earlier step that is still in the window.
    fn before(&self, step: usize, now: i64) -> Option<usize> {
        let mut at = step;
        loop {
            let entry = self.entries[at].as_ref();
            if entry.is_some_and(|entry| now - entry.start <= self.rules.window) {
                return Some(at);
            }
            if at == 0 || !self.is_optional(at - 1) {
                return None;
            }
            at -= 1;
        }
    }

    /// `own`: the event is one of several at the same time, and counts once.
    fn step(&mut self, step: usize, event: &Event, own: bool) {
        let Some(at) = self.before(step, event.time) else {
            return;
        };
        let Some(before) = &self.entries[at] else {
            return;
        };
        let next = &self.entries[step + 1];
        if next.as_ref().is_some_and(|next| next.start == before.start) {
            return;
        }
        if self.rules.value_step == Some(at) && !event.has_value {
            return;
        }
        if own && before.places.contains(&event.place) {
            return;
        }
        let mut entry = before.clone();
        if !self.is_optional(step) {
            entry.times.push(event.time);
            entry.places.push(event.place);
        }
        entry.steps |= 1 << step;
        let is_further = self.furthest.as_ref().is_none_or(|(furthest, last)| {
            step + 1 > *furthest || (step + 1 == *furthest && last.excluded)
        });
        if is_further {
            self.furthest = Some((step + 1, entry.clone()));
        }
        if !entry.excluded {
            self.entries[step + 1] = Some(entry);
        }
    }

    fn exclude(&mut self, step: usize, event: &Event) {
        let Some(at) = self.before(step, event.time) else {
            return;
        };
        let next = self.entries[step + 1].as_ref().map(|next| next.start);
        let Some(before) = &mut self.entries[at] else {
            return;
        };
        if next == Some(before.start) || before.excluded {
            return;
        }
        before.excluded = true;
        if let Some((furthest, entry)) = &mut self.furthest
            && *furthest == at
            && event.time - entry.start <= self.rules.window
        {
            entry.excluded = true;
        }
    }

    fn event(&mut self, event: &Event) {
        for step in bits(event.excludes).rev() {
            self.exclude(step, event);
        }
        for step in bits(event.steps).rev() {
            self.step(step, event, false);
        }
        if self.rules.order == StepOrder::Strict {
            for step in 0..self.rules.count {
                if event.steps & (1 << step) == 0 {
                    self.entries[step + 1] = None;
                }
            }
        }
    }
}

/// `None` if not even the first step was done, or something excluded them.
pub(super) fn reached(rules: &Rules, events: &[Event]) -> Option<Reached> {
    if rules.order == StepOrder::Unordered {
        return any_order(rules, events);
    }
    let mut walk = Walk {
        rules,
        entries: vec![None; rules.count + 1],
        furthest: None,
    };
    for same in events.chunk_by(|a, b| a.time == b.time) {
        walk.entries[0] = Some(Entry {
            start: same[0].time,
            ..Entry::default()
        });
        let kinds = |event: &Event| (event.steps, event.excludes);
        if same.iter().all(|event| kinds(event) == kinds(&same[0])) {
            same.iter().for_each(|event| walk.event(event));
        } else {
            // Which one was first is not known, so the order that goes furthest counts.
            for step in 0..rules.count {
                for event in same.iter().filter(|event| event.steps & (1 << step) != 0) {
                    walk.step(step, event, true);
                }
            }
        }
        if walk.entries[rules.count].is_some() {
            break;
        }
    }
    let (furthest, entry) = walk.furthest?;
    if entry.excluded {
        return None;
    }
    let passed = ((1u64 << furthest) - 1) as u32;
    let optional = (rules.optional & passed).count_ones() as usize;
    Some(Reached {
        steps: entry.steps,
        count: furthest - optional,
        times: entry.times,
        places: entry.places,
    })
}

/// The events of each step that are in the window of the newest one.
struct Open<'a> {
    rules: &'a Rules,
    /// Times and places.
    steps: Vec<VecDeque<(i64, usize)>>,
    done: usize,
}

impl<'a> Open<'a> {
    fn new(rules: &'a Rules) -> Self {
        Self {
            rules,
            steps: vec![VecDeque::new(); rules.count],
            done: 0,
        }
    }

    fn oldest(&self) -> Option<(usize, i64)> {
        let fronts = self.steps.iter().enumerate();
        let fronts = fronts.filter_map(|(step, events)| Some((step, events.front()?.0)));
        fronts.min_by_key(|(_, time)| *time)
    }

    /// The oldest event, if it cannot be a start any more at this time.
    fn expired(&self, now: i64) -> Option<(usize, i64)> {
        let (step, time) = self.oldest()?;
        let is_open = self.done < self.rules.count && time + self.rules.window >= now;
        (!is_open).then_some((step, time))
    }

    fn drop_first(&mut self, step: usize) {
        self.steps[step].pop_front();
        if self.steps[step].is_empty() {
            self.done -= 1;
        }
    }

    fn add(&mut self, event: &Event) {
        // An event is a step or an exclusion, and never both.
        if event.steps == 0 {
            self.steps.iter_mut().for_each(VecDeque::clear);
            self.done = 0;
            return;
        }
        let last = |step: &usize| self.steps[*step].back().map_or(i64::MIN, |last| last.0);
        let Some(step) = bits(event.steps).min_by_key(last) else {
            return;
        };
        if self.rules.value_step == Some(self.done) && !event.has_value {
            return;
        }
        if self.steps[step].is_empty() {
            self.done += 1;
        }
        self.steps[step].push_back((event.time, event.place));
    }

    fn firsts(&self) -> Vec<(i64, usize)> {
        let fronts = self.steps.iter().filter_map(VecDeque::front);
        let mut firsts: Vec<_> = fronts.copied().collect();
        firsts.sort_unstable();
        firsts
    }
}

fn any_order(rules: &Rules, events: &[Event]) -> Option<Reached> {
    let mut open = Open::new(rules);
    let mut best: Vec<(i64, usize)> = vec![];
    for event in events {
        while let Some((step, _)) = open.expired(event.time) {
            if open.done > best.len() {
                best = open.firsts();
            }
            open.drop_first(step);
        }
        if best.len() == rules.count {
            break;
        }
        open.add(event);
    }
    if open.done > best.len() {
        best = open.firsts();
    }
    (!best.is_empty()).then(|| Reached {
        steps: ((1u64 << best.len()) - 1) as u32,
        count: best.len(),
        times: best.iter().map(|(time, _)| *time).collect(),
        places: best.iter().map(|(_, place)| *place).collect(),
    })
}

/// Someone who entered the funnel in one interval.
struct Entrance {
    furthest: usize,
    furthest_time: i64,
    exclusion: Exclusion,
    /// `entries[n]` is the time of the first step for those who did `n + 1` steps, and
    /// whether something excluded them after it.
    entries: Vec<Option<(i64, bool)>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Exclusion {
    None,
    /// After the furthest step.
    Open,
    /// Before it.
    Closed,
}

/// The intervals in which someone entered the funnel and came to step `from`, and
/// whether they also came to step `to`. `interval` gives the interval of a time.
pub(super) fn entrances(
    rules: &Rules,
    (from, to): (usize, usize),
    events: &[Event],
    interval: impl Fn(i64) -> usize,
) -> BTreeMap<usize, bool> {
    if rules.order == StepOrder::Unordered {
        return entrances_any_order(rules, (from, to), events, interval);
    }
    let mut done = BTreeMap::new();
    let mut open: BTreeMap<usize, Entrance> = BTreeMap::new();
    for event in events {
        let fits = |step| rules.value_step != Some(step) || event.has_value;
        for step in bits(event.excludes).rev().filter(|step| *step > 0) {
            for entrance in open.values_mut() {
                entrance.exclude(step, event.time, rules.window);
            }
        }
        for step in bits(event.steps).rev() {
            if step == 0 {
                let at = interval(event.time);
                if !fits(0) || done.contains_key(&at) {
                    continue;
                }
                let known = open.get_mut(&at).filter(|entrance| {
                    entrance.furthest > 0 || entrance.exclusion == Exclusion::None
                });
                if let Some(entrance) = known {
                    entrance.entries[0] = Some((event.time, false));
                    continue;
                }
                let mut entries = vec![None; rules.count];
                entries[0] = Some((event.time, false));
                let entrance = Entrance {
                    furthest: 0,
                    furthest_time: event.time,
                    exclusion: Exclusion::None,
                    entries,
                };
                open.insert(at, entrance);
                continue;
            }
            if !fits(step) {
                continue;
            }
            open.retain(|at, entrance| {
                let is_done = entrance.step(step, event.time, rules.window, to);
                if is_done {
                    done.insert(*at, true);
                }
                !is_done
            });
        }
        if rules.order == StepOrder::Strict {
            for entrance in open.values_mut() {
                for (step, entry) in entrance.entries.iter_mut().enumerate() {
                    if event.steps & (1 << step) == 0 {
                        *entry = None;
                    }
                }
            }
        }
    }
    let mut open_ones = open.values();
    if !open_ones.any(|entrance| entrance.exclusion == Exclusion::Closed) {
        for (at, entrance) in open {
            if entrance.furthest >= from && entrance.exclusion != Exclusion::Open {
                done.entry(at).or_insert(false);
            }
        }
    }
    done
}

impl Entrance {
    /// The time of the first step and whether it is excluded, if this step can follow.
    fn before(&self, step: usize, now: i64, window: i64) -> Option<(i64, bool)> {
        let (start, excluded) = self.entries[step - 1]?;
        let is_new = self.entries[step].is_none_or(|(other, _)| other != start);
        (now - start <= window && is_new).then_some((start, excluded))
    }

    /// Whether the goal is reached.
    fn step(&mut self, step: usize, now: i64, window: i64, to: usize) -> bool {
        let Some((start, excluded)) = self.before(step, now, window) else {
            return false;
        };
        if !excluded {
            self.entries[step] = Some((start, false));
        }
        if self.entries[to].is_some() {
            return true;
        }
        let is_further =
            step > self.furthest || (step == self.furthest && self.exclusion == Exclusion::Open);
        if is_further {
            self.furthest = step;
            self.furthest_time = now;
            self.exclusion = match excluded {
                true => Exclusion::Closed,
                false => Exclusion::None,
            };
        }
        false
    }

    fn exclude(&mut self, step: usize, now: i64, window: i64) {
        let Some((start, false)) = self.before(step, now, window) else {
            return;
        };
        self.entries[step - 1] = Some((start, true));
        if self.furthest == step - 1 && now - self.furthest_time <= window {
            self.exclusion = Exclusion::Open;
        }
    }
}

fn entrances_any_order(
    rules: &Rules,
    (from, to): (usize, usize),
    events: &[Event],
    interval: impl Fn(i64) -> usize,
) -> BTreeMap<usize, bool> {
    let mut open = Open::new(rules);
    let mut furthest: BTreeMap<usize, usize> = BTreeMap::new();
    let mut close = |open: &mut Open<'_>, (step, start): (usize, i64)| {
        let known = furthest.entry(interval(start)).or_default();
        *known = open.done.max(*known);
        open.drop_first(step);
    };
    for event in events {
        while let Some(oldest) = open.expired(event.time) {
            close(&mut open, oldest);
        }
        open.add(event);
    }
    while let Some(oldest) = open.oldest() {
        close(&mut open, oldest);
    }
    let all = furthest.into_iter();
    all.filter(|(_, steps)| *steps > from)
        .map(|(at, steps)| (at, steps > to))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000_000;

    fn rules(count: usize, order: StepOrder) -> Rules {
        Rules {
            count,
            order,
            window: 60 * MINUTE,
            optional: 0,
            value_step: None,
        }
    }

    /// `1a 2b`: `a` in minute 1 and `b` in minute 2. Capitals are exclusions after that
    /// step, `x` is another event, and `!` one without the value.
    fn events(text: &str) -> Vec<Event> {
        let events = text.split_whitespace().map(|event| {
            let start = event.find(|c: char| !c.is_ascii_digit()).unwrap();
            let mut made = Event {
                time: event[..start].parse::<i64>().unwrap() * MINUTE,
                steps: 0,
                excludes: 0,
                has_value: true,
                place: 0,
            };
            for c in event[start..].bytes() {
                match c {
                    b'a'..=b'e' => made.steps |= 1 << (c - b'a'),
                    b'A'..=b'E' => made.excludes |= 1 << (c - b'A' + 1),
                    b'!' => made.has_value = false,
                    _ => {}
                }
            }
            made
        });
        let events = events.enumerate();
        events
            .map(|(place, event)| Event { place, ..event })
            .collect()
    }

    /// The steps, and the minutes of each.
    fn walk(rules: &Rules, text: &str) -> String {
        match reached(rules, &events(text)) {
            None => "-".to_owned(),
            Some(reached) => {
                let steps = bits(reached.steps).map(|step| char::from(b'a' + step as u8));
                let times = reached.times.iter().map(|time| (time / MINUTE).to_string());
                let times: Vec<_> = times.collect();
                format!("{} {}", steps.collect::<String>(), times.join(","))
            }
        }
    }

    #[test]
    fn ordered() {
        let three = rules(3, StepOrder::Ordered);
        for (text, expected) in [
            ("1x", "-"),
            ("1b 2c", "-"),
            ("1a", "a 1"),
            ("1a 2x 3b 4c", "abc 1,3,4"),
            // The last start before the next step counts.
            ("1a 2a 3b 4c", "abc 2,3,4"),
            // The window starts at the first step, and its end belongs to it.
            ("0a 30b 60c", "abc 0,30,60"),
            ("0a 30b 61c", "ab 0,30"),
            ("0a 30b 40a 61c 62b 63c", "abc 40,62,63"),
            // Later attempts count too.
            ("0a 100a 101b", "ab 100,101"),
            // At the same time in any order, but each event once.
            ("1b 1a 2c", "abc 1,1,2"),
            ("1ab 2c", "a 1"),
            // Something excluded after the first step, and a new start.
            ("1a 2A 3b 4c", "-"),
            ("1a 2A", "-"),
            ("1a 2B 3b 4c", "abc 1,3,4"),
            ("1a 2A 3a 4b", "ab 3,4"),
            ("1a 2b 3A 4c", "abc 1,2,4"),
        ] {
            assert_eq!(walk(&three, text), expected, "{text}");
        }
        let same = rules(2, StepOrder::Ordered);
        assert_eq!(walk(&same, "1ab"), "a 1");
        assert_eq!(walk(&same, "1ab 5ab"), "ab 1,5");
    }

    #[test]
    fn strict_and_optional() {
        let strict = rules(3, StepOrder::Strict);
        for (text, expected) in [
            ("1a 2b 3c", "abc 1,2,3"),
            ("1a 2x 3b", "a 1"),
            ("1a 2b 3x 4c", "ab 1,2"),
            ("1a 2x 3a 4b", "ab 3,4"),
        ] {
            assert_eq!(walk(&strict, text), expected, "{text}");
        }
        let mut optional = rules(3, StepOrder::Ordered);
        optional.optional = 0b010;
        assert_eq!(walk(&optional, "1a 2b 3c"), "abc 1,3");
        assert_eq!(walk(&optional, "1a 3c"), "ac 1,3");
        assert_eq!(walk(&optional, "1a 3b"), "ab 1");
        let count = |text| reached(&optional, &events(text)).map(|reached| reached.count);
        assert_eq!(count("1a 2b 3c"), Some(2));
        assert_eq!(count("1a 2b"), Some(1));
    }

    #[test]
    fn unordered() {
        let three = rules(3, StepOrder::Unordered);
        for (text, expected) in [
            ("1x", "-"),
            ("1c", "a 1"),
            ("1c 2a 3b", "abc 1,2,3"),
            ("1c 2c 3a", "ab 1,3"),
            ("0c 30a 61b", "ab 0,30"),
            // An event goes to the step that waits longest.
            ("1ab 2ab 3c", "abc 1,2,3"),
        ] {
            assert_eq!(walk(&three, text), expected, "{text}");
        }
        // Something excluded in between.
        let mut list = events("1a 2x 3b 4c");
        list[1].excludes = 0b110;
        assert_eq!(reached(&three, &list).map(|reached| reached.count), Some(2));
    }

    #[test]
    fn values_of_a_step() {
        let mut second = rules(3, StepOrder::Ordered);
        second.value_step = Some(1);
        assert_eq!(walk(&second, "1a! 2b! 3b 4c!"), "abc 1,3,4");
        assert_eq!(walk(&second, "1a 2b! 4c"), "a 1");
        second.order = StepOrder::Unordered;
        second.value_step = Some(0);
        assert_eq!(walk(&second, "1c! 2a 3b!"), "ab 2,3");
    }

    #[test]
    fn intervals() {
        let trend = |rules: &Rules, steps, text: &str| {
            let hour = |time: i64| usize::try_from(time / MINUTE / 60).unwrap();
            let all = entrances(rules, steps, &events(text), hour).into_iter();
            all.map(|(at, done)| format!("{at}{}", if done { '+' } else { '-' }))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let three = rules(3, StepOrder::Ordered);
        for (steps, text, expected) in [
            ((0, 2), "1a 2b 3c", "0+"),
            ((0, 2), "1a 2b 70a", "0- 1-"),
            // The start decides the interval.
            ((0, 2), "50a 65b 70c 71a", "0+ 1-"),
            ((0, 1), "1a 2b", "0+"),
            // Only those who came to the second step.
            ((1, 2), "1a 70a 71b", "1-"),
            ((0, 2), "1a 2A 3b", ""),
            ((0, 2), "1a 2A 70a 71b 72c", "1+"),
        ] {
            assert_eq!(trend(&three, steps, text), expected, "{text}");
        }
        let strict = rules(3, StepOrder::Strict);
        assert_eq!(trend(&strict, (0, 2), "1a 2x 3b 4c"), "0-");
        let unordered = rules(3, StepOrder::Unordered);
        assert_eq!(trend(&unordered, (0, 2), "50c 65a 70b"), "0+ 1-");
        assert_eq!(trend(&unordered, (0, 2), "1c 100a"), "0- 1-");
    }
}
