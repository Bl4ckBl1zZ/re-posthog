//! Evaluation of all flags for one person. No input or output: what is stored
//! comes in as [`Stored`].

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};
use sha1::{Digest, Sha1};

use crate::matching::{FilterKind, Operator, PropertyFilter, Settings};
use crate::model::{CohortFailure, Condition, Definitions, Flag};
use crate::properties::Unread;
use crate::request::Place;

/// Who asks, as in the request.
#[derive(Debug, Clone, Default)]
pub struct Subject {
    pub distinct_id: String,
    pub device_id: Option<String>,
    /// The id before login, for experience continuity.
    pub anonymous_id: Option<String>,
    pub groups: Map<String, Value>,
    /// Win over stored properties.
    pub person_properties: Map<String, Value>,
    pub group_properties: HashMap<String, Map<String, Value>>,
    /// Treated as absent, even if stored.
    pub absent_person_properties: HashSet<String>,
    pub absent_group_properties: HashMap<String, HashSet<String>>,
}

impl Subject {
    /// Adds what the server knows: the distinct id and the group keys.
    pub fn complete(&mut self) {
        let distinct_id = Value::String(self.distinct_id.clone());
        self.person_properties
            .entry("distinct_id")
            .or_insert(distinct_id);
        for (group, key) in &self.groups {
            let properties = self.group_properties.entry(group.clone()).or_default();
            properties.insert("$group_key".into(), key.clone());
        }
    }

    fn group_key(&self, group: &str) -> Option<String> {
        usable_key(self.groups.get(group)?)
    }

    fn has_group_context(&self) -> bool {
        let given = self.group_properties.values().flatten();
        self.groups.values().any(|key| usable_key(key).is_some()) || { given }
            .any(|(key, value)| key != "$group_key" || usable_key(value).is_some())
    }

    fn has_person_property(&self, key: &str) -> bool {
        self.person_properties.contains_key(key) || self.absent_person_properties.contains(key)
    }

    fn has_group_property(&self, group: &str, key: &str) -> bool {
        let given = self.group_properties.get(group);
        given.is_some_and(|given| given.contains_key(key)) || self.lacks_group_property(group, key)
    }

    fn lacks_group_property(&self, group: &str, key: &str) -> bool {
        let absent = self.absent_group_properties.get(group);
        absent.is_some_and(|absent| absent.contains(key))
    }
}

/// A group key as text. An empty one, null and other types are no group.
fn usable_key(key: &Value) -> Option<String> {
    match key {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// Which flags this request asks for, by their position in the definitions.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Other flags are not computed at all. None: all flags.
    pub wanted: Option<HashSet<usize>>,
    /// Not in the response, and false for flags that depend on them.
    pub left_out: HashSet<usize>,
}

impl Selection {
    fn includes(&self, index: usize) -> bool {
        self.wanted
            .as_ref()
            .is_none_or(|wanted| wanted.contains(&index))
            && !self.left_out.contains(&index)
    }
}

/// What has to be read from the database for a request.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Needs {
    /// The person, their static cohorts and `groups`.
    pub properties: bool,
    /// Groups by index and key.
    pub groups: Vec<(i32, String)>,
    /// The ids stored for experience continuity.
    pub stored_ids: bool,
    /// The flags that fail when the properties cannot be read.
    flags: HashSet<usize>,
}

/// What was read. The default is right for what was not needed.
#[derive(Debug, Default)]
pub struct Stored {
    pub person_properties: Map<String, Value>,
    pub group_properties: HashMap<i32, Map<String, Value>>,
    pub static_cohorts: HashSet<i64>,
    /// By flag key.
    pub ids: HashMap<String, String>,
    pub properties_failed: bool,
    pub ids_failed: bool,
    /// Why, if the properties need too much memory. Then `properties_failed` is true as well.
    pub unread: Option<Unread>,
    /// For the memory of the properties.
    pub place: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reason {
    NoGroupType,
    NoConditionMatch,
    OutOfRolloutBound,
    ConditionMatch,
    HoldoutConditionValue,
    SuperConditionValue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub enabled: bool,
    pub failed: bool,
    pub variant: Option<String>,
    pub code: &'static str,
    pub description: String,
    pub condition_index: Option<usize>,
}

impl Outcome {
    fn new(reason: Reason, index: Option<usize>) -> Self {
        let (code, description) = match reason {
            Reason::SuperConditionValue => ("super_condition_value", "Super condition value"),
            Reason::HoldoutConditionValue => ("holdout_condition_value", "Holdout condition value"),
            Reason::ConditionMatch => ("condition_match", ""),
            Reason::OutOfRolloutBound => ("out_of_rollout_bound", "Out of rollout bound"),
            Reason::NoConditionMatch => ("no_condition_match", "No matching condition set"),
            Reason::NoGroupType => ("no_group_type", "No group type"),
        };
        let description = match (reason, index) {
            (Reason::ConditionMatch, Some(index)) => format!("Matched condition set {}", index + 1),
            _ => description.to_owned(),
        };
        Self {
            enabled: false,
            failed: false,
            variant: None,
            code,
            description,
            condition_index: index,
        }
    }

    fn missing_dependency() -> Self {
        let description = "Flag cannot be evaluated due to missing dependency";
        Self {
            code: "missing_dependency",
            description: description.into(),
            ..Self::new(Reason::NoGroupType, None)
        }
    }

    fn failed(failure: &Failure) -> Self {
        let (code, description) = match failure {
            Failure::Database => (
                "database_error",
                "Database connection error during evaluation",
            ),
            // SDKs know the code, and what it means for them is the same.
            Failure::Unread(Unread::Busy) => (
                "database_error",
                "The server has no memory for the stored properties now",
            ),
            Failure::Unread(Unread::TooLarge) => (
                "database_error",
                "The stored properties need too much memory",
            ),
            Failure::StoredIds => (
                "hash_key_override_error",
                "Failed to fetch hash key override for experience continuity",
            ),
            // Of a query that fails.
            Failure::UnreadableCohort => ("internal_error", "Internal error: Database query error"),
            Failure::Dependency => ("dependency_failed", "Flag dependency failed to evaluate"),
            Failure::Cohort(CohortFailure::NotFound) => {
                ("dependency_not_found_cohort", "Cohort dependency not found")
            }
            Failure::Cohort(CohortFailure::Cycle) => (
                "dependency_cycle_cohort",
                "Cohort dependency cycle detected",
            ),
            // PostHog's text for a flag that it cannot use.
            Failure::TooLarge | Failure::Cohort(CohortFailure::TooLarge) => {
                ("flag_data_parsing_error", "Failed to parse flag data")
            }
            Failure::Cohort(CohortFailure::Malformed) => (
                "cohort_filters_parsing_error",
                "Failed to parse cohort filters",
            ),
        };
        Self {
            failed: true,
            code,
            description: description.into(),
            ..Self::new(Reason::NoGroupType, None)
        }
    }

    /// The payload that belongs to the outcome.
    pub fn payload<'a>(&self, flag: &'a Flag) -> Option<&'a Value> {
        // PostHog sends the payload for an early access flag that was declined, too.
        let present = self.enabled || self.code == "super_condition_value";
        present.then(|| flag.payload(self.variant.as_deref()))?
    }
}

enum Failure {
    Database,
    Unread(Unread),
    StoredIds,
    Dependency,
    TooLarge,
    UnreadableCohort,
    Cohort(CohortFailure),
}

/// The flags of a response, by position in the definitions.
#[derive(Debug, Default)]
pub struct Evaluation {
    pub flags: Vec<(usize, Outcome)>,
    pub errors: bool,
}

/// `hash(prefix, identifier, salt)` of PostHog, from 0 to 1.
pub fn hash(prefix: &str, identifier: &str, salt: &str) -> f64 {
    let digest = Sha1::new()
        .chain_update(prefix)
        .chain_update(identifier)
        .chain_update(salt)
        .finalize();
    let first = digest
        .iter()
        .take(8)
        .fold(0, |number, byte| number << 8 | u64::from(*byte));
    (first >> 4) as f64 / 0xfff_ffff_ffff_ffff_u64 as f64
}

fn in_rollout(percentage: f64, hash: impl FnOnce() -> f64) -> bool {
    percentage == 100.0 || hash() <= percentage / 100.0
}

/// What the request needs from the database, decided as PostHog does: whether
/// stored properties are read at all can change a reason.
pub fn needs(definitions: &Definitions, selection: &Selection, subject: &Subject) -> Needs {
    let mut needs = Needs::default();
    let mut group_types = HashSet::new();
    for (index, flag) in definitions.flags.iter().enumerate() {
        if !selection.includes(index) || flag.in_cycle {
            continue;
        }
        needs.stored_ids |= flag.needs_stored_id();
        if needs_properties(definitions, flag, subject) {
            needs.flags.insert(index);
            group_types.extend(flag.group_types());
        }
    }
    needs.properties = !needs.flags.is_empty();
    for (name, index) in &definitions.group_types {
        if group_types.contains(index)
            && let Some(key) = subject.group_key(name)
        {
            needs.groups.push((*index, key));
        }
    }
    needs
}

fn needs_properties(definitions: &Definitions, flag: &Flag, subject: &Subject) -> bool {
    let filters = &flag.filters;
    let enrollment = filters.feature_enrollment == Some(true)
        && !subject.has_person_property(&flag.enrollment_key());
    let grouped = |condition: &Condition| flag.aggregation(condition).is_some();
    let condition_needs = |condition: &Condition| {
        condition.rollout() > 0.0
            && condition.properties.iter().any(|filter| match filter.kind {
                FilterKind::Cohort => true,
                FilterKind::Flag => false,
                FilterKind::Person | FilterKind::PersonMetadata => {
                    !subject.has_person_property(&filter.key)
                }
                FilterKind::Group => {
                    let index = filter.group_index(flag.aggregation(condition));
                    let name = index.and_then(|index| definitions.group_names.get(&index));
                    name.is_some_and(|name| {
                        subject.group_key(name).is_some()
                            && !subject.has_group_property(name, &filter.key)
                    })
                }
            })
    };
    filters.aggregation_group_type_index.is_some()
        || enrollment
        || filters
            .groups
            .iter()
            .any(|condition| grouped(condition) || condition_needs(condition))
}

/// Evaluates the selected flags.
pub fn evaluate(
    definitions: &Definitions,
    selection: &Selection,
    subject: &Subject,
    needs: &Needs,
    stored: &Stored,
    settings: Settings,
) -> Evaluation {
    Evaluator::new(definitions, subject, needs, stored, settings).run(selection)
}

/// What one condition says, for the page that tests a flag. SDKs never get this.
#[derive(Debug, Clone)]
pub struct Explained {
    /// `condition_match`, `out_of_rollout_bound`, `no_condition_match`, `no_group_type`, or
    /// that it is not known.
    pub code: &'static str,
    /// For each property filter, whether it matches. None: it cannot be evaluated.
    pub filters: Vec<Option<bool>>,
}

/// Asks each condition of a flag by itself, after the flags it depends on are evaluated. The
/// first one that matches decides, which [`evaluate`] tells.
pub fn explain(
    definitions: &Definitions,
    selection: &Selection,
    subject: &Subject,
    needs: &Needs,
    stored: &Stored,
    settings: Settings,
    index: usize,
) -> Vec<Explained> {
    let mut evaluator = Evaluator::new(definitions, subject, needs, stored, settings);
    evaluator.run(selection);
    let flag = &definitions.flags[index];
    let explained = flag.filters.groups.iter().map(|condition| {
        let aggregation = flag.aggregation(condition);
        let lacks_group = aggregation.is_some_and(|group| evaluator.group_key(group).is_none());
        let filters = condition.properties.iter().map(|filter| {
            // The filter alone, for everybody.
            let mut alone = condition.clone();
            alone.properties = vec![filter.clone()];
            alone.rollout_to_all();
            let (reason, _) = evaluator.condition(flag, &alone, aggregation).ok()?;
            Some(reason == Reason::ConditionMatch)
        });
        let filters = match lacks_group {
            true => vec![None; condition.properties.len()],
            false => filters.collect(),
        };
        let code = match evaluator.condition(flag, condition, aggregation) {
            _ if lacks_group => Outcome::new(Reason::NoGroupType, None).code,
            Ok((reason, _)) => Outcome::new(reason, None).code,
            Err(failure) => Outcome::failed(&failure).code,
        };
        Explained { code, filters }
    });
    explained.collect()
}

struct Evaluator<'a> {
    definitions: &'a Definitions,
    subject: &'a Subject,
    needs: &'a Needs,
    stored: &'a Stored,
    settings: Settings,
    has_group_context: bool,
    results: HashMap<i64, FlagValue<'a>>,
    failed: HashSet<i64>,
    cohorts: std::cell::RefCell<HashMap<i64, Result<bool, CohortFailure>>>,
}

/// The answer of a flag for the flags that depend on it.
#[derive(Debug, Clone, PartialEq)]
enum FlagValue<'a> {
    Off,
    On,
    Variant(std::borrow::Cow<'a, str>),
}

/// What a condition would give if the failed flag it depends on allowed it.
///
/// None for no match.
type Provisional = Option<Option<String>>;

impl<'a> Evaluator<'a> {
    fn new(
        definitions: &'a Definitions,
        subject: &'a Subject,
        needs: &'a Needs,
        stored: &'a Stored,
        settings: Settings,
    ) -> Self {
        Self {
            definitions,
            subject,
            needs,
            stored,
            settings,
            has_group_context: subject.has_group_context(),
            results: HashMap::new(),
            failed: HashSet::new(),
            cohorts: HashMap::new().into(),
        }
    }

    fn run(&mut self, selection: &Selection) -> Evaluation {
        let mut evaluation = Evaluation {
            errors: self.definitions.unreadable
                || self.stored.properties_failed
                || self.stored.ids_failed,
            ..Evaluation::default()
        };
        for &index in &selection.left_out {
            self.results
                .insert(self.definitions.flags[index].id, FlagValue::Off);
        }
        for (index, flag) in self.definitions.flags.iter().enumerate() {
            if flag.in_cycle {
                evaluation.errors |= !selection.left_out.contains(&index);
                continue;
            }
            if !selection.includes(index) {
                continue;
            }
            let result = if self.stored.properties_failed && self.needs.flags.contains(&index) {
                Err(self
                    .stored
                    .unread
                    .map_or(Failure::Database, Failure::Unread))
            } else if self.stored.ids_failed && flag.continuity {
                Err(Failure::StoredIds)
            } else if flag.unreadable_cohort {
                Err(Failure::UnreadableCohort)
            } else if flag.too_large {
                Err(Failure::TooLarge)
            } else if flag.missing_dependency {
                Ok(Outcome::missing_dependency())
            } else {
                self.flag(flag)
            };
            let outcome = match result {
                Ok(outcome) => {
                    let value = match (&outcome.variant, outcome.enabled) {
                        (_, false) => FlagValue::Off,
                        (None, true) => FlagValue::On,
                        (Some(variant), true) => FlagValue::Variant(variant.clone().into()),
                    };
                    self.results.insert(flag.id, value);
                    outcome
                }
                Err(failure) => {
                    evaluation.errors = true;
                    self.failed.insert(flag.id);
                    Outcome::failed(&failure)
                }
            };
            evaluation.flags.push((index, outcome));
        }
        evaluation
    }

    fn flag(&self, flag: &Flag) -> Result<Outcome, Failure> {
        let filters = &flag.filters;
        if filters.feature_enrollment == Some(true)
            && let Some(value) = self.person(&flag.enrollment_key())
        {
            return Ok(Outcome {
                enabled: value == "true" || value == &Value::Bool(true),
                ..Outcome::new(Reason::SuperConditionValue, Some(0))
            });
        }
        if let Some(holdout) = &filters.holdout {
            let percentage = holdout.exclusion_percentage.clamp(0.0, 100.0);
            let id = || self.identifier(flag, filters.aggregation_group_type_index, false);
            if in_rollout(percentage, || hash("holdout-", &id(), "")) {
                return Ok(Outcome {
                    enabled: true,
                    variant: Some(format!("holdout-{}", holdout.id)),
                    ..Outcome::new(Reason::HoldoutConditionValue, None)
                });
            }
        }

        let early_exit = filters.early_exit == Some(true);
        let mut best = (Reason::NoGroupType, None);
        let mut skipped_groups = false;
        let mut unknown_cohorts = false;
        let mut provisional: Vec<Provisional> = Vec::new();
        for (index, condition) in filters.groups.iter().enumerate() {
            let aggregation = flag.aggregation(condition);
            let has_device = self
                .subject
                .device_id
                .as_ref()
                .is_some_and(|id| !id.is_empty());
            let mut consider = |reason| {
                if best.0 <= reason {
                    best = (reason, Some(index));
                }
            };
            match aggregation {
                None if flag.buckets_on_device && !has_device && flag.needs_hash(condition) => {
                    consider(Reason::OutOfRolloutBound);
                    continue;
                }
                Some(group) if self.group_key(group).is_none() => {
                    skipped_groups = true;
                    consider(Reason::NoGroupType);
                    continue;
                }
                _ => {}
            }

            let (reason, unknown) = self.condition(flag, condition, aggregation)?;
            unknown_cohorts |= unknown;
            let filters = condition.properties.iter();
            if { filters }.any(|filter| self.failed_dependency(filter).is_some()) {
                let answer = match reason {
                    Reason::ConditionMatch => {
                        Some(Some(self.variant(flag, condition, aggregation)))
                    }
                    Reason::OutOfRolloutBound if early_exit => Some(None),
                    _ => None,
                };
                if let Some(answer) = answer {
                    provisional.push(answer);
                }
                if reason == Reason::ConditionMatch {
                    continue;
                }
            } else if early_exit && reason == Reason::OutOfRolloutBound {
                check_dependencies(&provisional, &None)?;
                return Ok(Outcome::new(reason, Some(index)));
            }
            consider(reason);
            if reason == Reason::ConditionMatch {
                let answer = Some(self.variant(flag, condition, aggregation));
                check_dependencies(&provisional, &answer)?;
                return Ok(Outcome {
                    enabled: true,
                    variant: answer.flatten(),
                    ..Outcome::new(reason, Some(index))
                });
            }
        }
        check_dependencies(&provisional, &None)?;

        let (reason, index) = best;
        let mut outcome = Outcome::new(reason, index);
        if reason == Reason::NoConditionMatch {
            if unknown_cohorts {
                outcome.description = UNKNOWN_COHORT.into();
            } else if skipped_groups {
                outcome.description = SKIPPED_GROUPS.into();
            }
        }
        Ok(outcome)
    }

    /// The reason, and whether it is a cohort whose members nobody computed.
    fn condition(
        &self,
        flag: &Flag,
        condition: &Condition,
        aggregation: Option<i32>,
    ) -> Result<(Reason, bool), Failure> {
        let no_match = (Reason::NoConditionMatch, false);
        if self.failed_dependencies_conflict(&condition.properties) {
            return Ok(no_match);
        }
        let mut cohorts = Vec::new();
        for filter in &condition.properties {
            let matches = match filter.kind {
                FilterKind::Cohort => {
                    cohorts.push(filter);
                    true
                }
                FilterKind::Flag => {
                    let value = filter.flag_id().and_then(|id| self.results.get(&id));
                    self.failed_dependency(filter).is_some()
                        || value.is_some_and(|value| flag_matches(filter, value))
                }
                FilterKind::Person | FilterKind::PersonMetadata => {
                    self.matches(filter, self.person(&filter.key))
                }
                FilterKind::Group => self.group_filter_matches(filter, aggregation),
            };
            if !matches {
                return Ok(no_match);
            }
        }
        if !cohorts.is_empty() && !self.needs.properties {
            return Ok(no_match);
        }
        let mut memberships = Vec::new();
        for filter in &cohorts {
            memberships.push(self.is_member(filter)?);
        }
        let mut both = cohorts.iter().zip(memberships);
        if !both.all(|(filter, member)| filter.cohort_matches(member)) {
            let known_operator = |f: &&PropertyFilter| {
                matches!(f.operator, None | Some(Operator::In | Operator::NotIn))
            };
            let mut ids = cohorts.iter().filter_map(|filter| filter.cohort_id());
            let unknown = cohorts.iter().all(known_operator)
                && ids.any(|id| self.definitions.is_behavioral(id));
            return Ok((Reason::NoConditionMatch, unknown));
        }
        let hash = || self.bucket(flag, aggregation, "");
        match in_rollout(condition.rollout(), hash) {
            true => Ok((Reason::ConditionMatch, false)),
            false => Ok((Reason::OutOfRolloutBound, false)),
        }
    }

    fn matches(&self, filter: &PropertyFilter, property: Option<&Value>) -> bool {
        filter
            .matches_value(property, &self.settings)
            .unwrap_or(false)
    }

    fn is_member(&self, filter: &PropertyFilter) -> Result<bool, Failure> {
        let id = filter.cohort_id();
        let id = id.ok_or(Failure::Cohort(CohortFailure::Malformed))?;
        let known = self.cohorts.borrow().get(&id).copied();
        let result = known.unwrap_or_else(|| {
            let matches = |filter: &PropertyFilter| self.matches(filter, self.person(&filter.key));
            let result = self
                .definitions
                .is_member(id, &self.stored.static_cohorts, &matches);
            self.cohorts.borrow_mut().insert(id, result);
            result
        });
        result.map_err(Failure::Cohort)
    }

    fn group_filter_matches(&self, filter: &PropertyFilter, aggregation: Option<i32>) -> bool {
        let index = filter.group_index(aggregation);
        let property = index.and_then(|index| self.group(index, &filter.key));
        // A property that the caller did not send and that was not looked up is
        // unknown, not missing: then not even `is_not` matches.
        let unknown = match index {
            Some(index) if self.has_group_context => {
                match self.definitions.group_names.get(&index) {
                    None => true,
                    Some(name) => {
                        let read = self.needs.groups.iter().any(|(read, _)| *read == index);
                        self.subject.group_key(name).is_some()
                            && !self.subject.lacks_group_property(name, &filter.key)
                            && !read
                    }
                }
            }
            _ => false,
        };
        !(unknown && property.is_none()) && self.matches(filter, property)
    }

    fn failed_dependency(&self, filter: &PropertyFilter) -> Option<i64> {
        let valid = filter.operator == Some(Operator::FlagEvaluatesTo)
            && matches!(filter.value, Some(Value::Bool(_) | Value::String(_)));
        filter
            .flag_id()
            .filter(|id| valid && self.failed.contains(id))
    }

    /// Whether no answer of a failed flag could satisfy all filters on it.
    fn failed_dependencies_conflict(&self, filters: &[PropertyFilter]) -> bool {
        if self.failed.is_empty() {
            return false;
        }
        let mut by_flag: HashMap<i64, Vec<&PropertyFilter>> = HashMap::new();
        for filter in filters {
            if let Some(id) = self.failed_dependency(filter) {
                by_flag.entry(id).or_default().push(filter);
            }
        }
        by_flag.values().any(|filters| {
            let variants = filters
                .iter()
                .filter_map(|filter| filter.value.as_ref()?.as_str());
            let variants = variants.map(|variant| FlagValue::Variant(variant.into()));
            let mut answers = [FlagValue::Off, FlagValue::On].into_iter().chain(variants);
            !answers.any(|answer| filters.iter().all(|filter| flag_matches(filter, &answer)))
        })
    }

    fn group_key(&self, index: i32) -> Option<String> {
        self.subject
            .group_key(self.definitions.group_names.get(&index)?)
    }

    fn identifier(&self, flag: &Flag, aggregation: Option<i32>, with_stored: bool) -> String {
        if let Some(group) = aggregation {
            return self.group_key(group).unwrap_or_default();
        }
        let device = self.subject.device_id.as_ref().filter(|id| !id.is_empty());
        if let Some(device) = device.filter(|_| flag.buckets_on_device) {
            return device.clone();
        }
        let stored = self.stored.ids.get(&flag.key).filter(|_| with_stored);
        let earlier = stored.or(self.subject.anonymous_id.as_ref());
        let earlier = earlier.filter(|_| flag.has_continuity());
        earlier.unwrap_or(&self.subject.distinct_id).clone()
    }

    /// The hash for rollouts and variants. An empty id is always in.
    fn bucket(&self, flag: &Flag, aggregation: Option<i32>, salt: &str) -> f64 {
        match self.identifier(flag, aggregation, true) {
            id if id.is_empty() => 0.0,
            id => hash(&format!("{}.", flag.key), &id, salt),
        }
    }

    fn variant(
        &self,
        flag: &Flag,
        condition: &Condition,
        aggregation: Option<i32>,
    ) -> Option<String> {
        if let Some(pinned) = flag.pinned_variant(condition) {
            return Some(pinned.to_owned());
        }
        if flag.variants().is_empty() {
            return None;
        }
        let hash = self.bucket(flag, aggregation, "variant");
        let mut total = 0.0;
        let chosen = flag.variants().iter().find(|variant| {
            total += variant.rollout_percentage / 100.0;
            hash < total
        });
        chosen.map(|variant| variant.key.clone())
    }

    /// What the request says about the person, or else what is stored. Nothing is copied: a
    /// property can be large.
    fn person(&self, key: &str) -> Option<&Value> {
        let subject = self.subject;
        let is_absent = |key: &str| subject.absent_person_properties.contains(key);
        let given = |key: &str| {
            let given = subject.person_properties.get(key);
            let stored = || self.stored.person_properties.get(key);
            given.or_else(stored).filter(|_| !is_absent(key))
        };
        if is_absent(key) {
            return None;
        }
        // Each of the two system names stands for the other one.
        let or_other = |key: &str| {
            let other = || other_name(key).and_then(given);
            given(key).or_else(other).filter(|_| !is_absent(key))
        };
        or_other(key).or_else(|| initial_of(key).and_then(or_other))
    }

    fn group(&self, index: i32, key: &str) -> Option<&Value> {
        let name = self.definitions.group_names.get(&index)?;
        if self.subject.lacks_group_property(name, key) {
            return None;
        }
        let given = self.subject.group_properties.get(name);
        let stored = || self.stored.group_properties.get(&index)?.get(key);
        given.and_then(|given| given.get(key)).or_else(stored)
    }
}

fn other_name(key: &str) -> Option<&'static str> {
    match key {
        "$os" => Some("$os_name"),
        "$os_name" => Some("$os"),
        _ => None,
    }
}

/// The property that fills this `$initial_*` one when it is missing.
fn initial_of(key: &str) -> Option<&'static str> {
    let rest = key.strip_prefix("$initial_")?;
    let mut names = INITIAL_PROPERTIES.into_iter();
    names.find(|name| name.trim_start_matches('$') == rest)
}

/// All stored properties that can decide what this one is.
pub fn sources(key: &str) -> impl Iterator<Item = String> {
    let current = initial_of(key);
    let names = [
        Some(key),
        other_name(key),
        current,
        current.and_then(other_name),
    ];
    names.into_iter().flatten().map(str::to_owned)
}

const UNKNOWN_COHORT: &str = "This condition targets a behavioral or realtime cohort. Its \
                              membership is not fully evaluated here, so this result can differ \
                              from the cohort's member list.";
const SKIPPED_GROUPS: &str = "No matching condition set (group conditions were not evaluated \
                              because no group type was provided)";

fn flag_matches(filter: &PropertyFilter, value: &FlagValue<'_>) -> bool {
    if filter.operator != Some(Operator::FlagEvaluatesTo) {
        return false;
    }
    match &filter.value {
        Some(Value::Bool(expected)) => *expected == (*value != FlagValue::Off),
        Some(Value::String(expected)) => {
            matches!(value, FlagValue::Variant(variant) if variant == expected)
        }
        _ => false,
    }
}

/// Fails if a condition whose dependency failed would have given another answer.
fn check_dependencies(
    provisional: &[Provisional],
    answer: &Option<Option<String>>,
) -> Result<(), Failure> {
    match provisional.iter().all(|candidate| candidate == answer) {
        true => Ok(()),
        false => Err(Failure::Dependency),
    }
}

/// `$initial_*` of these is filled from the current value when it is missing.
const INITIAL_PROPERTIES: [&str; 44] = [
    "$app_build",
    "$app_name",
    "$app_namespace",
    "$app_version",
    "$browser",
    "$browser_version",
    "$device_type",
    "$current_url",
    "$pathname",
    "$os",
    "$os_version",
    "$referring_domain",
    "$referrer",
    "$screen_height",
    "$screen_width",
    "$viewport_height",
    "$viewport_width",
    "$raw_user_agent",
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_content",
    "utm_term",
    "gclid",
    "gad_source",
    "gclsrc",
    "dclid",
    "gbraid",
    "wbraid",
    "fbclid",
    "msclkid",
    "twclid",
    "li_fat_id",
    "mc_cid",
    "igshid",
    "ttclid",
    "rdt_cid",
    "epik",
    "qclid",
    "sccid",
    "oppref",
    "bfcid",
    "irclid",
    "_kx",
];

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use proptest::prelude::*;
    use proptest::sample::select;

    use super::*;

    const KEYS: &[&str] = &[
        "$os",
        "$os_name",
        "$initial_os",
        "$initial_os_name",
        "$browser",
        "$initial_browser",
        "$initial_$browser",
        "utm_source",
        "$initial_utm_source",
        "_kx",
        "$initial__kx",
    ];

    /// All properties in one map, step by step as PostHog does it.
    fn merged(stored: &Stored, subject: &Subject) -> Map<String, Value> {
        let mut all = stored.person_properties.clone();
        all.extend(subject.person_properties.clone());
        let remove_absent = |all: &mut Map<String, Value>| {
            all.retain(|key, _| !subject.absent_person_properties.contains(key));
        };
        remove_absent(&mut all);
        match (all.get("$os").cloned(), all.get("$os_name").cloned()) {
            (Some(os), None) => drop(all.insert("$os_name".into(), os)),
            (None, Some(os)) => drop(all.insert("$os".into(), os)),
            _ => {}
        }
        remove_absent(&mut all);
        for name in INITIAL_PROPERTIES {
            let initial = format!("$initial_{}", name.trim_start_matches('$'));
            if !all.contains_key(&initial)
                && let Some(value) = all.get(name).cloned()
            {
                all.insert(initial, value);
            }
        }
        remove_absent(&mut all);
        all
    }

    fn properties() -> impl Strategy<Value = Map<String, Value>> {
        let value = prop_oneof![Just(Value::Null), (0..9).prop_map(Value::from)];
        let all = prop::collection::hash_map(select(KEYS), value, 0..6);
        all.prop_map(|all| {
            { all.into_iter() }
                .map(|(key, it)| (key.to_owned(), it))
                .collect()
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4000))]

        #[test]
        fn a_property_is_that_of_the_merged_ones(
            stored in properties(),
            given in properties(),
            absent in prop::collection::hash_set(select(KEYS), 0..4),
        ) {
            let subject = Subject {
                person_properties: given,
                absent_person_properties: absent.into_iter().map(str::to_owned).collect(),
                ..Subject::default()
            };
            let stored = Stored { person_properties: stored, ..Stored::default() };
            let expected = merged(&stored, &subject);
            let definitions = Definitions::default();
            let settings = Settings {
                timezone: chrono_tz::UTC,
                now: chrono::Utc::now(),
                explicit_exact: false,
                null_counts_as_not_set: false,
            };
            let evaluator = Evaluator {
                definitions: &definitions,
                subject: &subject,
                needs: &Needs::default(),
                stored: &stored,
                settings,
                has_group_context: false,
                results: HashMap::new(),
                failed: HashSet::new(),
                cohorts: HashMap::new().into(),
            };
            for &key in KEYS {
                prop_assert_eq!(evaluator.person(key), expected.get(key), "{}", key);
            }
        }

        #[test]
        fn the_sources_of_a_property_are_enough(
            all in properties(),
            given in properties(),
            key in select(KEYS),
        ) {
            let subject = Subject { person_properties: given, ..Subject::default() };
            let mut stored = Stored { person_properties: all, ..Stored::default() };
            let expected = merged(&stored, &subject).get(key).cloned();
            let used: HashSet<String> = sources(key).collect();
            stored.person_properties.retain(|key, _| used.contains(key));
            prop_assert_eq!(merged(&stored, &subject).get(key).cloned(), expected);
        }
    }
}
