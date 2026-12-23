//! The shapes of `/flags/` and `/decide/`.

use std::collections::BTreeMap;

use serde::Serialize;
use serde::ser::SerializeMap;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::evaluate::{Evaluation, Outcome};
use crate::model::{Definitions, Flag};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// `/decide/?v=1`: the keys of enabled flags.
    Keys,
    /// `/decide/?v=2`: enabled flags with their values.
    Enabled,
    /// All values and payloads.
    Legacy,
    V2,
    V4,
}

impl Shape {
    /// The shape for the path and the query, and whether the config is included.
    pub fn choose(decide: bool, version: Option<&str>, config: Option<&str>) -> (Self, bool) {
        let version = version.filter(|version| !version.is_empty());
        let config = config.map(|config| {
            !matches!(
                config.to_ascii_lowercase().as_str(),
                "false" | "0" | "no" | "off"
            )
        });
        if !decide && version.is_none() && config.is_none() {
            return (Self::V2, true);
        }
        let version = version.map_or(1, |version| version.trim().parse::<i32>().unwrap_or(1));
        let shape = match (decide, version) {
            (true, ..=1) => Self::Keys,
            (true, 2) => Self::Enabled,
            (true, 3) | (false, ..=1) => Self::Legacy,
            (false, 4) => Self::V4,
            _ => Self::V2,
        };
        (shape, config.unwrap_or(decide))
    }
}

pub struct FlagsResponse<'a> {
    pub shape: Shape,
    pub request_id: Uuid,
    /// Milliseconds since 1970.
    pub evaluated_at: i64,
    /// At the top level of the response.
    pub config: Option<&'a Map<String, Value>>,
    pub definitions: &'a Definitions,
    pub evaluation: &'a Evaluation,
}

#[derive(Serialize)]
struct Reason<'a> {
    code: &'a str,
    condition_index: Option<usize>,
    description: &'a str,
}

#[derive(Serialize)]
struct Metadata<'a> {
    id: i64,
    version: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    config_version: Option<i32>,
    description: Option<&'a str>,
    payload: Option<&'a Value>,
    has_experiment: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    variant_key: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum FlagValue<'a> {
    On(bool),
    Variant(&'a str),
}

impl<'a> FlagValue<'a> {
    fn of(outcome: &'a Outcome) -> Self {
        match &outcome.variant {
            Some(variant) if outcome.enabled => Self::Variant(variant),
            _ => Self::On(outcome.enabled),
        }
    }
}

#[derive(Serialize)]
struct Details<'a> {
    key: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    variant: Option<Option<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Option<FlagValue<'a>>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    failed: bool,
    reason: Reason<'a>,
    metadata: Metadata<'a>,
}

impl<'a> Details<'a> {
    fn new(shape: Shape, flag: &'a Flag, outcome: &'a Outcome) -> Self {
        let v4 = shape == Shape::V4;
        let variant = outcome.variant.as_deref();
        Self {
            key: &flag.key,
            enabled: (!v4).then_some(outcome.enabled),
            variant: (!v4).then_some(variant),
            value: v4.then(|| (!outcome.failed).then(|| FlagValue::of(outcome))),
            failed: outcome.failed,
            reason: Reason {
                code: outcome.code,
                condition_index: outcome.condition_index,
                description: &outcome.description,
            },
            metadata: Metadata {
                id: flag.id,
                version: flag.version,
                config_version: v4.then_some(1),
                description: None,
                payload: outcome.payload(flag),
                has_experiment: flag.has_experiment,
                variant_key: variant.filter(|_| v4),
            },
        }
    }
}

impl Serialize for FlagsResponse<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let flags = self.evaluation.flags.iter();
        let flags = flags.map(|(index, outcome)| (&self.definitions.flags[*index], outcome));
        let key = |flag: &Flag| flag.key.clone();
        let mut map = serializer.serialize_map(None)?;
        for (key, value) in self.config.into_iter().flatten() {
            map.serialize_entry(key, value)?;
        }
        if !matches!(self.shape, Shape::Keys | Shape::Enabled) {
            map.serialize_entry("errorsWhileComputingFlags", &self.evaluation.errors)?;
        }
        match self.shape {
            Shape::Keys => {
                let enabled = flags.filter(|(_, outcome)| outcome.enabled);
                let mut keys: Vec<_> = enabled.map(|(flag, _)| &flag.key).collect();
                keys.sort();
                map.serialize_entry("featureFlags", &keys)?;
            }
            Shape::Enabled => {
                let enabled = flags.filter(|(_, outcome)| outcome.enabled);
                let values: BTreeMap<_, _> = enabled
                    .map(|(flag, outcome)| (key(flag), FlagValue::of(outcome)))
                    .collect();
                map.serialize_entry("featureFlags", &values)?;
            }
            Shape::Legacy => {
                let payloads = flags.clone().filter_map(|(flag, outcome)| {
                    let payload = outcome.payload(flag).filter(|payload| !payload.is_null())?;
                    Some((key(flag), payload))
                });
                let payloads: BTreeMap<_, _> = payloads.collect();
                let values: BTreeMap<_, _> = flags
                    .map(|(flag, outcome)| (key(flag), FlagValue::of(outcome)))
                    .collect();
                map.serialize_entry("featureFlags", &values)?;
                map.serialize_entry("featureFlagPayloads", &payloads)?;
            }
            Shape::V2 | Shape::V4 => {
                let details: BTreeMap<_, _> = flags
                    .map(|(flag, outcome)| (&flag.key, Details::new(self.shape, flag, outcome)))
                    .collect();
                map.serialize_entry("flags", &details)?;
            }
        }
        map.serialize_entry("requestId", &self.request_id)?;
        map.serialize_entry("evaluatedAt", &self.evaluated_at)?;
        map.end()
    }
}
