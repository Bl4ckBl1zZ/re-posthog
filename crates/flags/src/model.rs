//! Flags and cohorts as they are stored, prepared for evaluation.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use crate::evaluate;
use crate::matching::{FilterKind, Operator, Patterns, PropertyFilter};

/// Deeper cohort trees fail, as in PostHog.
const MAX_COHORT_DEPTH: usize = 64;

/// Memory for the compiled patterns of one flag. PostHog has no such limit, so it is far
/// above what a flag needs: 1,000 patterns like `^\w+@example\.com$`, or six of the
/// largest ones that PostHog accepts. A flag above it fails, so that SDKs keep their last
/// value.
const MAX_FLAG_PATTERNS: usize = 64 << 20;
/// The same for all flags and cohorts of a team. Older flags go first.
pub const MAX_TEAM_PATTERNS: usize = 128 << 20;

/// In a cohort that was made from PostHog's old `groups` column. PostHog's flags server
/// does not read that column, so nobody is in the cohort until somebody saves it anew.
const FROM_LEGACY_GROUPS: &str = "from_legacy_groups";

// The flattened fields hold nothing. With them, serde reads an object only, as PostHog
// does, and not also a list of the values in order.

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Filters {
    #[serde(default)]
    pub groups: Vec<Condition>,
    multivariate: Option<Multivariate>,
    pub aggregation_group_type_index: Option<i32>,
    payloads: Option<Value>,
    pub feature_enrollment: Option<bool>,
    pub holdout: Option<Holdout>,
    pub early_exit: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
struct Multivariate {
    variants: Vec<Variant>,
    #[serde(flatten)]
    _rest: IgnoredAny,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Variant {
    pub key: String,
    /// Not used, but a flag where it is not a text cannot be read.
    #[serde(rename = "name")]
    _name: Option<String>,
    pub rollout_percentage: f64,
    #[serde(flatten)]
    _rest: IgnoredAny,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Holdout {
    pub id: i64,
    pub exclusion_percentage: f64,
    #[serde(flatten)]
    _rest: IgnoredAny,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Condition {
    #[serde(default, deserialize_with = "null_as_empty")]
    pub properties: Vec<PropertyFilter>,
    rollout_percentage: Option<f64>,
    variant: Option<String>,
    /// Absent: as the flag. Null: persons.
    #[serde(default, deserialize_with = "present")]
    aggregation_group_type_index: Option<Option<i32>>,
    #[serde(flatten)]
    _rest: IgnoredAny,
}

fn null_as_empty<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<PropertyFilter>, D::Error> {
    Ok(Option::deserialize(from)?.unwrap_or_default())
}

fn present<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Option<i32>>, D::Error> {
    Option::deserialize(from).map(Some)
}

impl Condition {
    pub fn rollout(&self) -> f64 {
        self.rollout_percentage.unwrap_or(100.0)
    }

    /// To ask only what its filters say.
    pub fn rollout_to_all(&mut self) {
        self.rollout_percentage = Some(100.0);
    }
}

/// Which version of the format a document of a flag says it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    One,
    Two,
    /// Another version, or no object.
    Other,
}

impl Format {
    fn of_version(version: Option<f64>) -> Self {
        match version {
            Some(1.0) => Self::One,
            Some(2.0) => Self::Two,
            _ => Self::Other,
        }
    }

    pub fn of(filters: &Value) -> Self {
        match filters {
            Value::Object(filters) => match filters.get("version") {
                None => Self::One,
                Some(version) => Self::of_version(version.as_f64()),
            },
            _ => Self::Other,
        }
    }

    /// Of JSON that serde cannot hold as a [`Value`]: a number is out of range, or it is
    /// nested too deeply. PostHog reads the version of such a document in the same way.
    pub fn of_text(json: &str) -> Self {
        // Reads the values one by one, so that none of them has to be held.
        struct Version(Format);
        impl<'de> Deserialize<'de> for Version {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                struct Visitor;
                impl<'de> serde::de::Visitor<'de> for Visitor {
                    type Value = Format;

                    fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        to.write_str("an object")
                    }

                    fn visit_map<A: serde::de::MapAccess<'de>>(
                        self,
                        mut map: A,
                    ) -> Result<Format, A::Error> {
                        let mut format = Format::One;
                        while let Some(key) = map.next_key::<String>()? {
                            if key == "version" {
                                let version: &RawValue = map.next_value()?;
                                format = Format::of_version(version.get().parse().ok());
                            } else {
                                map.next_value::<IgnoredAny>()?;
                            }
                        }
                        Ok(format)
                    }
                }
                from.deserialize_map(Visitor).map(Self)
            }
        }
        serde_json::from_str::<Version>(json).map_or(Self::Other, |version| version.0)
    }
}

/// A row of `feature_flags`.
#[derive(Debug, Clone)]
pub struct FlagRow {
    pub id: i64,
    pub key: String,
    pub name: String,
    pub active: bool,
    pub ensure_experience_continuity: bool,
    pub version: i32,
    pub evaluation_runtime: String,
    pub bucketing_identifier: String,
    pub evaluation_contexts: Vec<String>,
    pub has_encrypted_payloads: bool,
    /// An experiment uses it, which can also be a draft or have ended.
    pub has_experiment: bool,
    pub filters: Value,
    /// If serde cannot hold the stored document. Then `filters` is null.
    pub undecodable: Option<Format>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    All,
    Client,
    Server,
}

impl Runtime {
    pub fn parse(text: &str) -> Self {
        match text.to_ascii_lowercase().as_str() {
            "client" => Self::Client,
            "server" => Self::Server,
            _ => Self::All,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Flag {
    pub id: i64,
    pub key: String,
    pub version: i32,
    pub active: bool,
    pub runtime: Runtime,
    pub contexts: Vec<String>,
    pub continuity: bool,
    pub buckets_on_device: bool,
    pub has_experiment: bool,
    pub filters: Filters,
    /// Depends on a flag that does not exist, directly or not.
    pub missing_dependency: bool,
    /// Is in a dependency cycle, or depends on a flag in one.
    pub in_cycle: bool,
    /// Its patterns need too much memory.
    pub too_large: bool,
    /// It uses a cohort that serde cannot hold, directly or through another one. PostHog
    /// reads all cohorts at once, so the flag fails whatever its other conditions say.
    pub unreadable_cohort: bool,
}

impl Flag {
    /// Only the filters, to ask questions about them.
    pub fn with_filters(filters: Filters) -> Self {
        Self {
            id: 0,
            key: String::new(),
            version: 0,
            active: true,
            runtime: Runtime::All,
            contexts: vec![],
            continuity: false,
            buckets_on_device: false,
            has_experiment: false,
            filters,
            missing_dependency: false,
            in_cycle: false,
            too_large: false,
            unreadable_cohort: false,
        }
    }

    pub fn aggregation(&self, condition: &Condition) -> Option<i32> {
        let own = condition.aggregation_group_type_index;
        own.unwrap_or(self.filters.aggregation_group_type_index)
    }

    pub fn variants(&self) -> &[Variant] {
        let variants = self.filters.multivariate.as_ref();
        variants.map_or(&[], |multivariate| &multivariate.variants)
    }

    pub fn pinned_variant<'a>(&self, condition: &'a Condition) -> Option<&'a str> {
        let pinned = condition.variant.as_deref()?;
        let exists = self.variants().iter().any(|variant| variant.key == pinned);
        exists.then_some(pinned)
    }

    pub fn payload(&self, variant: Option<&str>) -> Option<&Value> {
        let payloads = self.filters.payloads.as_ref()?;
        payloads.get(variant.unwrap_or("true"))
    }

    pub fn enrollment_key(&self) -> String {
        format!("$feature_enrollment/{}", self.key)
    }

    /// Whether the condition's result depends on who is hashed.
    pub fn needs_hash(&self, condition: &Condition) -> bool {
        let mut reachable = self
            .variants()
            .iter()
            .filter(|v| v.rollout_percentage > 0.0);
        let first_is_certain = reachable
            .next()
            .is_none_or(|v| v.rollout_percentage >= 100.0);
        condition.rollout() < 100.0
            || (!first_is_certain && self.pinned_variant(condition).is_none())
    }

    /// Continuity applies to flags that hash the distinct id.
    pub fn has_continuity(&self) -> bool {
        self.continuity
            && self.filters.aggregation_group_type_index.is_none()
            && !self.buckets_on_device
    }

    /// Whether the stored id could change the result.
    pub fn needs_stored_id(&self) -> bool {
        let variants = self.variants();
        let certain = match variants.iter().position(|v| v.rollout_percentage > 0.0) {
            Some(first) => variants[first].rollout_percentage >= 100.0,
            None => true,
        };
        let partial = |condition: &Condition| condition.rollout() < 100.0;
        self.has_continuity() && (!certain || self.filters.groups.iter().any(partial))
    }

    fn properties(&self) -> impl Iterator<Item = &PropertyFilter> {
        self.filters
            .groups
            .iter()
            .flat_map(|condition| &condition.properties)
    }

    fn depends_on(&self) -> HashSet<i64> {
        let active = self.properties().filter(|_| self.active);
        active.filter_map(PropertyFilter::flag_id).collect()
    }

    /// The group types that conditions or their filters refer to.
    pub fn group_types(&self) -> HashSet<i32> {
        let mut indexes: HashSet<_> = self
            .filters
            .aggregation_group_type_index
            .into_iter()
            .collect();
        for condition in &self.filters.groups {
            let aggregation = self.aggregation(condition);
            indexes.extend(aggregation);
            let filters = condition.properties.iter();
            indexes.extend(filters.filter_map(|filter| filter.group_index(aggregation)));
        }
        indexes
    }
}

impl PropertyFilter {
    /// The flag that a flag filter names by id.
    pub fn flag_id(&self) -> Option<i64> {
        let key = (self.kind == FilterKind::Flag).then_some(&self.key)?;
        key.parse::<i32>().ok().map(i64::from)
    }

    pub fn cohort_id(&self) -> Option<i64> {
        if self.kind != FilterKind::Cohort {
            return None;
        }
        cohort_id(self.value.as_ref()?)
    }

    pub fn group_index(&self, aggregation: Option<i32>) -> Option<i32> {
        if self.kind != FilterKind::Group {
            return None;
        }
        self.group_type_index.or(aggregation)
    }

    /// Whether a cohort filter matches, given the membership.
    pub fn cohort_matches(&self, member: bool) -> bool {
        match self.operator {
            None | Some(Operator::In) => member,
            Some(Operator::NotIn) => !member,
            Some(_) => false,
        }
    }
}

pub fn cohort_id(value: &Value) -> Option<i64> {
    let id = match value {
        Value::Number(number) => number.as_i64()?,
        Value::String(text) => text.parse().ok()?,
        _ => return None,
    };
    i32::try_from(id).ok().map(i64::from)
}

/// A row of `cohorts` that is not deleted.
#[derive(Debug, Clone)]
pub struct CohortRow {
    pub id: i64,
    pub is_static: bool,
    pub filters: Value,
    /// Serde cannot hold the stored document. Then `filters` is null.
    pub undecodable: bool,
}

#[derive(Debug, Clone)]
pub struct Cohort {
    pub is_static: bool,
    /// None matches nobody.
    root: Option<Group>,
    /// Itself last, after every cohort it refers to; or why it cannot be computed.
    order: Result<Vec<i64>, CohortFailure>,
    /// Refers to events, which only a calculation can answer.
    behavioral: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CohortFailure {
    NotFound,
    Cycle,
    Malformed,
    /// Its patterns need too much memory.
    TooLarge,
}

#[derive(Debug, Clone, Deserialize)]
struct CohortFilters {
    properties: Group,
}

#[derive(Debug, Clone, Deserialize)]
struct Group {
    #[serde(rename = "type")]
    kind: GroupKind,
    values: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
enum GroupKind {
    #[serde(rename = "AND", alias = "property")]
    And,
    #[serde(rename = "OR")]
    Or,
    /// Whether anybody matches is unknown.
    #[serde(other)]
    Unsupported,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(from = "Value")]
enum Item {
    Filter(Box<PropertyFilter>),
    Group(Group),
    /// A filter of a known type that cannot be read.
    Malformed,
    /// A filter of another type, such as `behavioral`. Matches nobody.
    Unsupported,
}

impl From<Value> for Item {
    fn from(value: Value) -> Self {
        if let Ok(filter) = PropertyFilter::deserialize(&value) {
            return Self::Filter(Box::new(filter));
        }
        if let Ok(group) = Group::deserialize(&value) {
            return Self::Group(group);
        }
        let kind = value.get("type").map(FilterKind::deserialize);
        match kind {
            Some(Ok(_)) => Self::Malformed,
            _ => Self::Unsupported,
        }
    }
}

impl Group {
    fn filters<'a>(&'a self, found: &mut Vec<&'a PropertyFilter>) {
        for item in &self.values {
            match item {
                Item::Filter(filter) => found.push(filter),
                Item::Group(group) => group.filters(found),
                Item::Malformed | Item::Unsupported => {}
            }
        }
    }

    /// The cohorts that decide this group. Unsupported groups decide nothing.
    fn references(&self, depth: usize, found: &mut Vec<i64>) -> Result<(), CohortFailure> {
        if self.kind == GroupKind::Unsupported {
            return Ok(());
        }
        if depth > MAX_COHORT_DEPTH && !self.values.is_empty() {
            return Err(CohortFailure::Malformed);
        }
        for item in &self.values {
            match item {
                Item::Group(group) => group.references(depth + 1, found)?,
                Item::Filter(filter) if filter.kind == FilterKind::Cohort => {
                    found.push(filter.cohort_id().ok_or(CohortFailure::Malformed)?);
                }
                Item::Malformed => return Err(CohortFailure::Malformed),
                Item::Filter(_) | Item::Unsupported => {}
            }
        }
        Ok(())
    }

    /// None when unknown.
    fn matches(
        &self,
        members: &HashMap<i64, Option<bool>>,
        filter_matches: &dyn Fn(&PropertyFilter) -> bool,
    ) -> Option<bool> {
        let decisive = match self.kind {
            GroupKind::Or => true,
            GroupKind::And => false,
            GroupKind::Unsupported => return None,
        };
        let mut unknown = false;
        for item in &self.values {
            let result = match item {
                Item::Group(group) => group.matches(members, filter_matches),
                Item::Filter(filter) => match filter.cohort_id() {
                    Some(id) => {
                        let member = members.get(&id).copied().unwrap_or(Some(false));
                        member.map(|member| filter.cohort_matches(member) != filter.negation)
                    }
                    None => Some(filter_matches(filter) != filter.negation),
                },
                Item::Malformed | Item::Unsupported => Some(false),
            };
            match result {
                Some(result) if result == decisive => return Some(decisive),
                Some(_) => {}
                None => unknown = true,
            }
        }
        (!unknown).then_some(!decisive)
    }
}

/// JSON deeper than this is not read, so that reading cannot exhaust the stack.
pub const MAX_JSON_DEPTH: usize = 300;

pub fn depth_within(value: &Value, limit: usize) -> bool {
    let mut pending = vec![(value, 0)];
    while let Some((value, depth)) = pending.pop() {
        if depth > limit {
            return false;
        }
        match value {
            Value::Array(items) => pending.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(items) => pending.extend(items.values().map(|item| (item, depth + 1))),
            _ => {}
        }
    }
    true
}

pub fn has_behavioral_filter(value: &Value) -> bool {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items),
            Value::Object(items) => {
                let kind = items.get("type").and_then(Value::as_str);
                if let Some("behavioral" | "lifecycle") = kind {
                    return true;
                }
                pending.extend(items.get("values"));
                pending.extend(items.get("properties"));
            }
            _ => {}
        }
    }
    false
}

/// The cohorts that the filters of a cohort name anywhere.
pub fn referenced_cohorts(value: &Value) -> Vec<i64> {
    let mut found = Vec::new();
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            Value::Array(items) => pending.extend(items),
            Value::Object(items) => {
                if items.get("type").is_some_and(|kind| kind == "cohort") {
                    found.extend(items.get("value").and_then(cohort_id));
                }
                pending.extend(items.values());
            }
            _ => {}
        }
    }
    found
}

/// All flags and cohorts of a team, with dependencies resolved.
#[derive(Debug, Default)]
pub struct Definitions {
    /// In an order in which every flag comes after the flags it depends on.
    pub flags: Vec<Flag>,
    pub by_id: HashMap<i64, usize>,
    pub cohorts: HashMap<i64, Cohort>,
    pub static_cohorts: Vec<i64>,
    pub group_types: HashMap<String, i32>,
    pub group_names: HashMap<i32, String>,
    /// The keys of all properties that a flag or a cohort looks at.
    pub used_keys: HashSet<String>,
    /// Some enabled flags cannot be read. They are not in `flags`, and every answer
    /// says so, because SDKs then keep the last value.
    pub unreadable: bool,
    /// Some flag is enabled, also one that is not in `flags`.
    pub has_enabled: bool,
    /// About the memory that the compiled patterns take.
    pub pattern_bytes: usize,
}

/// A flag's own key, and the keys of flags that it depends on.
type Dependents = HashMap<i64, Vec<i64>>;

fn transitive(start: impl IntoIterator<Item = i64>, dependents: &Dependents) -> HashSet<i64> {
    let mut pending: Vec<i64> = start.into_iter().collect();
    let mut found: HashSet<i64> = pending.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for &dependent in dependents.get(&id).into_iter().flatten() {
            if found.insert(dependent) {
                pending.push(dependent);
            }
        }
    }
    found
}

impl Definitions {
    /// `rows` without deleted flags.
    pub fn new(
        rows: Vec<FlagRow>,
        cohorts: Vec<CohortRow>,
        group_types: Vec<(String, i32)>,
    ) -> Self {
        let has_enabled = rows.iter().any(|row| row.active);
        let mut unreadable = false;
        let mut omitted = Vec::new();
        let mut patterns = Patterns::new(MAX_TEAM_PATTERNS);
        let mut flags = BTreeMap::new();
        // Encrypted payloads are for `remote_config` only, and nothing can depend on them.
        for row in rows.into_iter().filter(|row| !row.has_encrypted_payloads) {
            let filters = read_filters(&row.filters);
            let undecodable = row.undecodable.is_some();
            match row.undecodable.unwrap_or(Format::of(&row.filters)) {
                Format::One if filters.is_some() || !row.active => {}
                Format::One if undecodable || has_conditions(&row.filters) => {
                    tracing::warn!(flag = row.id, "the filters of a flag cannot be read");
                    unreadable = true;
                    continue;
                }
                // PostHog evaluates these. What depends on one is left out too, since any
                // answer could be wrong, and SDKs keep the last value of all.
                Format::Two if row.active => {
                    tracing::warn!(flag = row.id, "filters of version 2 are not supported");
                    unreadable = true;
                    omitted.push(row.id);
                }
                _ => omitted.push(row.id),
            }
            let mut flag = Flag {
                id: row.id,
                key: row.key,
                version: row.version,
                active: row.active,
                runtime: Runtime::parse(&row.evaluation_runtime),
                contexts: row.evaluation_contexts,
                continuity: row.ensure_experience_continuity,
                buckets_on_device: row.bucketing_identifier == "device_id",
                has_experiment: row.has_experiment,
                filters: filters.filter(|_| row.active).unwrap_or_default(),
                missing_dependency: false,
                in_cycle: false,
                too_large: false,
                unreadable_cohort: false,
            };
            flag.too_large = prepare(flag.properties(), &mut patterns).is_none();
            if flag.too_large {
                tracing::warn!(flag = row.id, "the patterns of a flag need too much memory");
            }
            flags.insert(row.id, flag);
        }

        let mut dependents = Dependents::new();
        for flag in flags.values() {
            for id in flag.depends_on() {
                dependents.entry(id).or_default().push(flag.id);
            }
        }
        let left_out = transitive(omitted, &dependents);
        flags.retain(|id, _| !left_out.contains(id));

        let missing = dependents.keys().filter(|id| !flags.contains_key(id));
        let missing = transitive(missing.copied(), &dependents);
        let mut waits_for: HashMap<i64, usize> = flags
            .values()
            .map(|flag| {
                let known = |id: &i64| flags.contains_key(id);
                (
                    flag.id,
                    flag.depends_on().iter().filter(|id| known(id)).count(),
                )
            })
            .collect();
        let mut ready: Vec<i64> = flags.keys().copied().rev().collect();
        ready.retain(|id| waits_for[id] == 0);
        let mut sorted = Vec::with_capacity(flags.len());
        while let Some(id) = ready.pop() {
            for dependent in dependents.get(&id).into_iter().flatten() {
                if let Some(count) = waits_for.get_mut(dependent) {
                    *count -= 1;
                    if *count == 0 {
                        ready.push(*dependent);
                    }
                }
            }
            let mut flag = flags.remove(&id).expect("each flag is ready once");
            flag.missing_dependency = missing.contains(&id);
            sorted.push(flag);
        }
        sorted.extend(flags.into_values().map(|flag| Flag {
            in_cycle: true,
            ..flag
        }));

        let by_id = sorted
            .iter()
            .enumerate()
            .map(|(index, flag)| (flag.id, index))
            .collect();
        let needed = sorted.iter().flat_map(Flag::properties);
        let needed: Vec<i64> = needed.filter_map(PropertyFilter::cohort_id).collect();
        let (cohorts, unreadable_cohorts) = read_cohorts(cohorts, needed, &mut patterns);
        for flag in &mut sorted {
            let is_unreadable = |filter: &PropertyFilter| {
                let id = filter.cohort_id();
                id.is_some_and(|id| unreadable_cohorts.contains(&id))
            };
            let uses_one = flag.properties().any(is_unreadable);
            flag.unreadable_cohort = uses_one;
        }
        let is_static = cohorts.iter().filter(|(_, cohort)| cohort.is_static);
        let mut filters: Vec<_> = sorted.iter().flat_map(Flag::properties).collect();
        let roots = cohorts.values().filter_map(|cohort| cohort.root.as_ref());
        roots.for_each(|root| root.filters(&mut filters));
        let enrollments = sorted
            .iter()
            .filter(|flag| flag.filters.feature_enrollment.is_some());
        let used_keys = { filters.iter() }
            .flat_map(|filter| evaluate::sources(&filter.key))
            .chain(enrollments.map(Flag::enrollment_key))
            .collect();
        Self {
            used_keys,
            by_id,
            static_cohorts: is_static.map(|(id, _)| *id).collect(),
            cohorts,
            group_names: group_types
                .iter()
                .map(|(name, id)| (*id, name.clone()))
                .collect(),
            group_types: group_types.into_iter().collect(),
            flags: sorted,
            unreadable,
            has_enabled,
            pattern_bytes: MAX_TEAM_PATTERNS - patterns.left(),
        }
    }

    /// The flags with these keys and all flags they depend on.
    pub fn with_dependencies(&self, keys: &[String]) -> HashSet<usize> {
        let keys: HashSet<&str> = keys.iter().map(String::as_str).collect();
        let wanted = |index: &usize| keys.contains(self.flags[*index].key.as_str());
        let mut pending: Vec<usize> = (0..self.flags.len()).filter(wanted).collect();
        let mut found: HashSet<usize> = pending.iter().copied().collect();
        while let Some(index) = pending.pop() {
            for id in self.flags[index].depends_on() {
                if let Some(&dependency) = self.by_id.get(&id)
                    && found.insert(dependency)
                {
                    pending.push(dependency);
                }
            }
        }
        found
    }

    /// Whether the person is in the cohort. `known` has the static cohorts.
    pub fn is_member(
        &self,
        id: i64,
        known: &HashSet<i64>,
        filter_matches: &dyn Fn(&PropertyFilter) -> bool,
    ) -> Result<bool, CohortFailure> {
        let cohort = self.cohorts.get(&id).ok_or(CohortFailure::NotFound)?;
        if cohort.is_static {
            return Ok(known.contains(&id));
        }
        let mut members = HashMap::new();
        for id in cohort.order.as_ref().map_err(|failure| *failure)? {
            let cohort = &self.cohorts[id];
            let member = match &cohort.root {
                _ if cohort.is_static => Some(known.contains(id)),
                None => Some(false),
                Some(root) => root.matches(&members, filter_matches),
            };
            members.insert(*id, member);
        }
        members
            .get(&id)
            .copied()
            .flatten()
            .ok_or(CohortFailure::Malformed)
    }

    pub fn is_behavioral(&self, cohort: i64) -> bool {
        self.cohorts
            .get(&cohort)
            .is_some_and(|cohort| cohort.behavioral)
    }
}

pub fn is_version_1(filters: &Value) -> bool {
    Format::of(filters) == Format::One
}

/// Whether PostHog's cache builder finds the conditions of a version 1 document
/// (`python_reads_conditions` in `config_format.rs`). It leaves out a flag where it does
/// not, with all that depend on it and without an error.
fn has_conditions(filters: &Value) -> bool {
    let list = |value: Option<&Value>| match value {
        Some(Value::Array(items)) => Some(items.clone()),
        Some(value) if !crate::is_falsy(value) => None,
        _ => Some(vec![]),
    };
    let readable = |condition: &Value| {
        let properties = condition.as_object().map(|c| list(c.get("properties")));
        properties
            .flatten()
            .is_some_and(|properties| properties.iter().all(Value::is_object))
    };
    list(filters.get("groups")).is_some_and(|conditions| conditions.iter().all(readable))
}

/// Compiles the patterns of a flag or a cohort. None if they take too much memory.
fn prepare<'a>(
    filters: impl IntoIterator<Item = &'a PropertyFilter>,
    patterns: &mut Patterns,
) -> Option<()> {
    let start = patterns.left();
    for filter in filters {
        let used = start - patterns.left();
        filter.prepare(patterns, MAX_FLAG_PATTERNS.saturating_sub(used))?;
    }
    Some(())
}

/// About the memory that the patterns of stored filters take. None if it is more than a
/// flag may have.
pub fn pattern_bytes(filters: &Value) -> Option<usize> {
    let flag = Flag::with_filters(read_filters(filters).unwrap_or_default());
    let mut patterns = Patterns::new(MAX_FLAG_PATTERNS);
    prepare(flag.properties(), &mut patterns)?;
    Some(MAX_FLAG_PATTERNS - patterns.left())
}

/// The stored filters of a flag as PostHog's flags server reads them, or None if it
/// cannot: another version, a wrong type anywhere, or an unknown operator. The one place
/// that decides this, also for imported flags. Patterns are not looked at: an invalid one
/// matches nothing.
pub fn read_filters(filters: &Value) -> Option<Filters> {
    let readable = is_version_1(filters) && depth_within(filters, MAX_JSON_DEPTH);
    readable.then(|| Filters::deserialize(filters).ok())?
}

/// The needed cohorts and those they refer to. Also those that refer to one that serde
/// cannot hold, and that one itself.
fn read_cohorts(
    rows: Vec<CohortRow>,
    needed: Vec<i64>,
    patterns: &mut Patterns,
) -> (HashMap<i64, Cohort>, HashSet<i64>) {
    let mut rows: HashMap<i64, CohortRow> = rows.into_iter().map(|row| (row.id, row)).collect();
    let mut references = HashMap::new();
    let mut unreadable = Vec::new();
    let mut users = Dependents::new();
    let mut cohorts = HashMap::new();
    let mut pending = needed;
    while let Some(id) = pending.pop() {
        let Some(mut row) = rows.remove(&id) else {
            continue;
        };
        if row.filters.get(FROM_LEGACY_GROUPS) == Some(&Value::Bool(true)) {
            row.filters = Value::Null;
        }
        let empty = row.filters.is_null() || row.filters == Value::Object(Map::new());
        let readable = !row.is_static && depth_within(&row.filters, MAX_JSON_DEPTH);
        let filters = readable.then(|| CohortFilters::deserialize(&row.filters).ok());
        let root = filters.flatten().map(|filters| filters.properties);
        let mut found = Vec::new();
        let result = match &root {
            Some(root) => root.references(0, &mut found).and_then(|()| {
                let mut filters = Vec::new();
                root.filters(&mut filters);
                prepare(filters, patterns).ok_or_else(|| {
                    tracing::warn!(cohort = id, "the patterns of a cohort need too much memory");
                    CohortFailure::TooLarge
                })
            }),
            None if row.is_static || (empty && !row.undecodable) => Ok(()),
            None => Err(CohortFailure::Malformed),
        };
        if row.undecodable {
            unreadable.push(id);
        }
        for other in &found {
            users.entry(*other).or_default().push(id);
        }
        pending.extend(&found);
        references.insert(id, result.map(|()| found));
        let cohort = Cohort {
            is_static: row.is_static,
            root,
            order: Ok(vec![]),
            behavioral: has_behavioral_filter(&row.filters),
        };
        cohorts.insert(id, cohort);
    }
    for id in cohorts.keys().copied().collect::<Vec<_>>() {
        let order = cohort_order(id, &references);
        if let Some(cohort) = cohorts.get_mut(&id) {
            cohort.order = order;
        }
    }
    let unreadable = transitive(unreadable, &users);
    (cohorts, unreadable)
}

type References = HashMap<i64, Result<Vec<i64>, CohortFailure>>;

fn cohort_order(id: i64, references: &References) -> Result<Vec<i64>, CohortFailure> {
    let mut order = Vec::new();
    let mut started = HashSet::new();
    let mut done = HashSet::new();
    let mut cycle = false;
    let mut pending = vec![(id, false)];
    while let Some((id, finished)) = pending.pop() {
        if finished {
            done.insert(id);
            order.push(id);
            continue;
        }
        if done.contains(&id) {
            continue;
        }
        if !started.insert(id) {
            cycle = true;
            continue;
        }
        let found = references.get(&id).ok_or(CohortFailure::NotFound)?;
        let found = found.as_ref().map_err(|failure| *failure)?;
        pending.push((id, true));
        pending.extend(found.iter().map(|id| (*id, false)));
    }
    if cycle {
        Err(CohortFailure::Cycle)
    } else {
        Ok(order)
    }
}
