//! What an event means: the rules of PostHog's ingestion for one event.
//!
//! [`skip`] decides whether an event is stored, and [`build`] makes its row and the
//! change to its person. Both depend only on their arguments, so a batch that is
//! done again after a crash gives the same result.

use std::collections::HashMap;

use app_core::event::CapturedEvent;
use app_core::geoip::GeoIp;
use app_core::persons::{GroupChange, Merge, MergeKind, PersonChange, Properties};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cookieless::Ids;
use crate::elements::{cut, take_chain};
use crate::json::{Object, is_truthy, js_string, quoted};

/// Why an event is not stored. The names are those of PostHog's warnings where it
/// has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Skip {
    /// The record cannot be read. It is kept in a file.
    Unreadable,
    UnknownToken,
    /// The same event arrived shortly before.
    Duplicate,
    TooOld,
    PersonProcessingDisabled,
    NotAllowedWithoutPerson,
    InvalidGroupSet,
    GroupKeyTooLong,
    GroupTypeTooLong,
    DistinctIdTooLong,
    /// Heatmaps are not stored yet.
    Heatmap,
    ClientWarning,
    CookielessDisabled,
    CookielessNoUserAgent,
    CookielessNoIp,
    CookielessNoHost,
    CookielessOutOfRange,
    CookielessUnsupported,
}

impl Skip {
    pub fn name(self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable_record",
            Self::UnknownToken => "unknown_token",
            Self::Duplicate => "duplicate",
            Self::TooOld => "event_dropped_too_old",
            Self::PersonProcessingDisabled => "event_dropped_person_processing_disabled",
            Self::NotAllowedWithoutPerson => "invalid_event_when_process_person_profile_is_false",
            Self::InvalidGroupSet => "invalid_group_set",
            Self::GroupKeyTooLong => "group_key_too_long",
            Self::GroupTypeTooLong => "group_type_too_long",
            Self::DistinctIdTooLong => "skipping_event_invalid_distinct_id",
            Self::Heatmap => "heatmap_not_stored",
            Self::ClientWarning => "client_ingestion_warning",
            Self::CookielessDisabled => "cookieless_team_disabled",
            Self::CookielessNoUserAgent => "cookieless_missing_user_agent",
            Self::CookielessNoIp => "cookieless_missing_ip",
            Self::CookielessNoHost => "cookieless_missing_host",
            Self::CookielessOutOfRange => "cookieless_timestamp_out_of_range",
            Self::CookielessUnsupported => "cookieless_unsupported_event",
        }
    }
}

/// The settings of a team that decide what happens to its events. Kept with the
/// batch, because they can change before a batch is done again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    pub anonymize_ips: bool,
    pub person_processing_opt_out: bool,
    pub cookieless_enabled: bool,
    pub drop_events_older_than_seconds: Option<i64>,
    pub timezone: String,
}

const MAX_NAME: usize = 200;
const MAX_ID: usize = 400;

/// Properties that describe the visitor and are copied from the event.
const PERSON_KEYS: [&str; 46] = [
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
    "$os_name",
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
    "utm_name",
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
    "irclid",
    "_kx",
    "epik",
    "qclid",
    "sccid",
    "oppref",
    "bfcid",
];

const GEOIP_KEYS: [&str; 15] = [
    "city_name",
    "city_confidence",
    "subdivision_2_name",
    "subdivision_2_code",
    "subdivision_1_name",
    "subdivision_1_code",
    "country_name",
    "country_code",
    "continent_name",
    "continent_code",
    "postal_code",
    "latitude",
    "longitude",
    "accuracy_radius",
    "time_zone",
];

/// Left over in events of older browser clients. The first can have 247 KB.
const BLOAT: [&str; 4] = [
    "ph_product_tours",
    "$product_tours_activated",
    "$override_feature_flag_payloads",
    "$heatmap_data",
];

pub const GROUP_KEYS: [&str; 5] = ["$group_0", "$group_1", "$group_2", "$group_3", "$group_4"];

/// The name as it is stored.
pub fn event_name(event: &CapturedEvent) -> &str {
    cut(&event.event, MAX_NAME)
}

pub fn is_cookieless(properties: &Object<'_>) -> bool {
    is_truthy(properties.get("$cookieless_mode"))
}

/// Whether the event may create or change a person.
fn processes_person(event: &CapturedEvent, properties: &Object<'_>, rules: &Rules) -> bool {
    !event.skip_person_processing
        && !rules.person_processing_opt_out
        // Anything else than a real `false` counts as true.
        && properties.get("$process_person_profile") != Some("false")
}

/// The reason not to store the event, apart from those that need more than the event
/// itself: unknown tokens, duplicates and cookieless ids.
pub fn skip(event: &CapturedEvent, properties: &Object<'_>, rules: &Rules) -> Option<Skip> {
    match event.event.as_str() {
        "$$client_ingestion_warning" => return Some(Skip::ClientWarning),
        "$$heatmap" => return Some(Skip::Heatmap),
        _ => {}
    }
    let too_long = |text: &str| text.len() > MAX_ID && text.encode_utf16().count() > MAX_ID;
    if too_long(&event.distinct_id) {
        return Some(Skip::DistinctIdTooLong);
    }
    let is_group = event.event == "$groupidentify";
    if is_group {
        let too_long = |key| properties.get(key).is_some_and(|raw| too_long(&text_of(raw)));
        if too_long("$group_key") {
            return Some(Skip::GroupKeyTooLong);
        }
        if too_long("$group_type") {
            return Some(Skip::GroupTypeTooLong);
        }
    }
    // Zero counts as not set, as in PostHog.
    if let Some(limit) = rules.drop_events_older_than_seconds.filter(|limit| *limit != 0) {
        let age = event.received_at - event.timestamp;
        if age.num_milliseconds() > limit.saturating_mul(1000) {
            return Some(Skip::TooOld);
        }
    }
    let needs_person = is_group || merge_property(&event.event).is_some();
    if needs_person && !event.skip_person_processing && !processes_person(event, properties, rules)
    {
        return Some(if rules.person_processing_opt_out {
            Skip::PersonProcessingDisabled
        } else {
            Skip::NotAllowedWithoutPerson
        });
    }
    if is_group && processes_person(event, properties, rules) {
        let set = properties.get("$group_set");
        if set.is_some_and(|raw| raw != "null" && !raw.starts_with('{')) {
            return Some(Skip::InvalidGroupSet);
        }
    }
    None
}

/// The group types that the event names, which need an index before [`build`].
pub fn group_types(
    event: &CapturedEvent,
    properties: &Object<'_>,
    rules: &Rules,
) -> Vec<String> {
    if !processes_person(event, properties, rules) {
        return vec![];
    }
    let mut types = vec![];
    if let Some(groups) = properties.get("$groups").and_then(|raw| Object::parse(raw).ok()) {
        types.extend(groups.iter().map(|(kind, _)| kind.to_owned()));
    }
    if event.event == "$groupidentify" && is_truthy(properties.get("$group_type")) {
        types.extend(properties.get("$group_type").map(text_of));
    }
    types.retain(|kind| kind.encode_utf16().count() <= MAX_ID);
    types
}

/// Strings as they are, everything else as JSON.
fn text_of(raw: &str) -> String {
    if raw.starts_with('"') {
        serde_json::from_str(raw).unwrap_or_default()
    } else {
        raw.into()
    }
}

/// The property with the other id, for the events that merge persons.
fn merge_property(event: &str) -> Option<(&'static str, MergeKind)> {
    match event {
        "$identify" => Some(("$anon_distinct_id", MergeKind::Safe)),
        "$create_alias" => Some(("alias", MergeKind::Safe)),
        "$merge_dangerously" => Some(("alias", MergeKind::Force)),
        _ => None,
    }
}

/// An event that is ready except for its person.
#[derive(Debug)]
pub struct Built {
    pub event: String,
    pub distinct_id: String,
    pub timestamp: DateTime<Utc>,
    /// JSON.
    pub properties: String,
    pub elements_chain: String,
    pub groups: [String; 5],
    pub session_id: String,
    /// Applied on top of the person's properties in the row, because an event shows
    /// what it sets, also if that was changed before it was stored.
    pub set: Properties,
    /// `None`: the person is not looked up, and the event stays without one.
    pub change: Option<PersonChange>,
    pub group: Option<GroupChange>,
}

/// What [`build`] needs besides the event.
pub struct Surroundings<'a> {
    pub rules: &'a Rules,
    pub geoip: &'a dyn GeoIp,
    /// Index of each group type of the project. `None`: there was no room.
    pub group_types: &'a HashMap<String, Option<u8>>,
    pub cookieless: Option<&'a Ids>,
}

/// Fits every event that [`skip`] lets through, in the order of PostHog's steps.
/// `look` sees the final properties.
pub fn build<'a>(
    event: &CapturedEvent,
    mut properties: Object<'a>,
    around: &Surroundings<'_>,
    look: impl FnOnce(&Object<'_>),
) -> Built {
    let rules = around.rules;
    let process = processes_person(event, &properties, rules);
    let mut distinct_id = event.distinct_id.replace('\0', "\u{fffd}");
    let mut set = object_in(&properties, "$set");
    let mut set_once = object_in(&properties, "$set_once");
    let mut ip = event.ip.map(|ip| ip.to_string());

    if let Some(ids) = around.cookieless {
        properties.remove("$distinct_id");
        properties.set_text("$device_id", &ids.device_id);
        properties.set_text("$session_id", &ids.session_id);
        if event.event == "$identify" {
            properties.set_text("$anon_distinct_id", &ids.distinct_id);
        } else if ids.replace {
            distinct_id.clone_from(&ids.distinct_id);
        }
        // What the ids were made from must not be stored.
        for key in ["$ip", "$raw_user_agent", "$cookieless_extra"] {
            properties.remove(key);
        }
        set.remove("$raw_user_agent");
        set_once.remove("$initial_raw_user_agent");
        ip = None;
    }
    if event.event == "survey shown" && !set.contains("$survey_last_seen_date") {
        set.set_text("$survey_last_seen_date", &iso(event.timestamp));
    }
    if !is_truthy(properties.get("$ip"))
        && let Some(ip) = &ip
    {
        properties.set_text("$ip", ip);
    }
    if let Some(sent_at) = event.sent_at {
        properties.set_text("$sent_at", &iso(sent_at));
    }
    if let Some(id) = properties.text("$session_id") {
        properties.set_text("$session_id", &session_id(id));
    }
    add_place(&mut properties, &mut set, &mut set_once, around.geoip);

    let is_server = properties.get("$is_server") == Some("true");
    if !is_server && !properties.contains("$os") {
        let name = properties.get("$os_name").map(str::to_owned);
        if let Some(name) = name {
            properties.set_raw("$os", name);
        }
    }
    // Group events belong to a group and leave the person alone.
    let changes_person = process && event.event != "$groupidentify";
    if changes_person {
        copy_to_person(&properties, &mut set, &mut set_once, is_server);
        for (key, object) in [("$set", &set), ("$set_once", &set_once)] {
            if object.iter().next().is_some() {
                properties.set_raw(key, object.to_json());
            }
        }
    }
    let unset = if changes_person { unset_keys(&properties) } else { vec![] };
    if !changes_person {
        for key in ["$set", "$set_once", "$unset"] {
            properties.remove(key);
        }
        set = Object::default();
        set_once = Object::default();
    }
    if process {
        properties.remove("$process_person_profile");
    } else {
        properties.set_raw("$process_person_profile", "false");
    }

    if rules.anonymize_ips {
        properties.remove("$ip");
    }
    for key in BLOAT {
        properties.remove(key);
    }
    let group = add_groups(event, &mut properties, around.group_types, process);
    let elements_chain = take_chain(&mut properties);
    let groups = GROUP_KEYS.map(|key| {
        let raw = properties.get(key).filter(|raw| *raw != "null");
        raw.map(text_of).unwrap_or_default()
    });

    let change = (!event.skip_person_processing).then(|| {
        let merge = process.then(|| merge(event, &properties, &distinct_id)).flatten();
        // PostHog marks the person also when the merge is then refused because the
        // source is identified, but not if one of the ids is no real id.
        let is_id = |id: &str| !is_illegal(id);
        let identify = merge.as_ref().is_some_and(|merge| {
            merge.source != distinct_id && is_id(&merge.source) && is_id(&distinct_id)
        });
        // Exceptions come by another way in PostHog and never change the person.
        let denied = event.event == "$exception";
        let mut once = set_once.to_properties();
        let set = set.to_properties();
        once.retain(|key, _| !set.contains_key(key));
        PersonChange {
            distinct_id: distinct_id.clone(),
            event_uuid: event.uuid,
            timestamp: event.timestamp,
            process,
            merge,
            identify,
            set: if denied { Properties::new() } else { set },
            set_once: if denied { Properties::new() } else { once },
            unset: if denied { vec![] } else { unset },
        }
    });
    look(&properties);
    Built {
        event: event_name(event).into(),
        distinct_id,
        timestamp: event.timestamp,
        session_id: properties.get("$session_id").filter(|raw| *raw != "null").map(text_of).unwrap_or_default(),
        properties: properties.to_json(),
        elements_chain,
        groups,
        set: set.to_properties(),
        change,
        group,
    }
}

/// A copy, so that it does not borrow from the properties that hold it.
fn object_in(properties: &Object<'_>, key: &str) -> Object<'static> {
    let mut copy = Object::default();
    if let Some(object) = properties.get(key).and_then(|raw| Object::parse(raw).ok()) {
        for (key, value) in object.iter() {
            copy.set_raw(key.to_owned(), value.to_owned());
        }
    }
    copy
}

pub fn iso(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// In lower case if it is a uuid.
fn session_id(id: String) -> String {
    let is_uuid = id.len() == 36 && uuid::Uuid::try_parse(&id).is_ok();
    if is_uuid { id.to_ascii_lowercase() } else { id }
}

fn add_place(
    properties: &mut Object<'_>,
    set: &mut Object<'_>,
    set_once: &mut Object<'_>,
    geoip: &dyn GeoIp,
) {
    if is_truthy(properties.get("$geoip_disable")) {
        return;
    }
    let ip = properties.text("$ip").and_then(|ip| ip.trim().parse().ok());
    let place = ip.map(|ip| geoip.properties(ip)).unwrap_or_default();
    if place.is_empty() {
        return;
    }
    // The person gets all of them, so that no part of an earlier place stays.
    for key in GEOIP_KEYS {
        set.set_raw(format!("$geoip_{key}"), "null");
        set_once.set_raw(format!("$initial_geoip_{key}"), "null");
    }
    for (key, value) in place {
        let json = value.to_string();
        let name = key.strip_prefix('$').unwrap_or(&key);
        set_once.set_raw(format!("$initial_{name}"), json.clone());
        set.set_raw(key.clone(), json.clone());
        properties.set_raw(key, json);
    }
}

fn copy_to_person(
    properties: &Object<'_>,
    set: &mut Object<'_>,
    set_once: &mut Object<'_>,
    is_server: bool,
) {
    for key in PERSON_KEYS {
        let Some(value) = properties.get(key) else {
            continue;
        };
        // The system of a server says nothing about the person.
        if is_server && matches!(key, "$os" | "$os_version") {
            continue;
        }
        if !set.contains(key) {
            set.set_raw(key, value.to_owned());
        }
        // Browsers send null for each missing campaign parameter. Kept as the first
        // value, it would block the real one.
        let initial = format!("$initial_{}", key.trim_start_matches('$'));
        if value != "null" && !set_once.contains(&initial) {
            set_once.set_raw(initial, value.to_owned());
        }
    }
    if let Some(name) = properties.get("$os_name").filter(|_| !is_server) {
        if name != "null" && !set_once.contains("$initial_os") {
            set_once.set_raw("$initial_os", name.to_owned());
        }
        set.remove("$os_name");
        set_once.remove("$initial_os_name");
    }
}

/// `$unset` is a list of keys, or an object with them.
fn unset_keys(properties: &Object<'_>) -> Vec<String> {
    let value = properties.get("$unset").and_then(|raw| serde_json::from_str(raw).ok());
    match value {
        Some(Value::Array(keys)) => {
            let text = |key| if let Value::String(key) = key { Some(key) } else { None };
            keys.into_iter().filter_map(text).collect()
        }
        Some(Value::Object(keys)) => keys.into_iter().map(|(key, _)| key).collect(),
        _ => vec![],
    }
}

fn merge(event: &CapturedEvent, properties: &Object<'_>, distinct_id: &str) -> Option<Merge> {
    let (property, kind) = merge_property(&event.event)?;
    let raw = properties.get(property)?;
    // An empty alias is no alias, but `$identify` looks only whether there is an id.
    if property == "alias" && !is_truthy(Some(raw)) {
        return None;
    }
    let source = js_string(raw);
    // Sent by servers that only set properties.
    (source != distinct_id).then_some(Merge { source, kind })
}

/// Ids that a bug sends for many people, so that merging them would mix those.
pub fn is_illegal(id: &str) -> bool {
    const ANY_CASE: [&str; 10] = [
        "anonymous",
        "guest",
        "distinctid",
        "distinct_id",
        "id",
        "not_authenticated",
        "email",
        "undefined",
        "true",
        "false",
    ];
    const EXACT: [&str; 7] =
        ["[object Object]", "NaN", "None", "none", "null", "0", "$posthog_cookieless"];
    let unquoted = ['\'', '"'].into_iter().find_map(|quote| {
        let inner = id.strip_prefix(quote)?.strip_suffix(quote)?;
        Some(inner)
    });
    let bare = unquoted.unwrap_or(id);
    id.trim().is_empty()
        || id.contains('\0')
        || id.chars().count() > MAX_ID
        || EXACT.contains(&bare)
        || ANY_CASE.iter().any(|illegal| illegal.eq_ignore_ascii_case(bare))
}

fn add_groups(
    event: &CapturedEvent,
    properties: &mut Object<'_>,
    types: &HashMap<String, Option<u8>>,
    process: bool,
) -> Option<GroupChange> {
    if !process {
        for key in GROUP_KEYS {
            properties.remove(key);
        }
        return None;
    }
    let index = |kind: &str| types.get(kind).copied().flatten();
    for (kind, key) in object_in(properties, "$groups").iter() {
        if let Some(index) = index(kind) {
            properties.set_raw(GROUP_KEYS[usize::from(index)], key.to_owned());
        }
    }
    let given = |key: &str| properties.get(key).filter(|raw| is_truthy(Some(raw)));
    if event.event != "$groupidentify" {
        return None;
    }
    let (kind, key) = (given("$group_type")?, given("$group_key")?);
    Some(GroupChange {
        type_index: index(&text_of(kind))?,
        key: text_of(key).replace('\0', "\u{fffd}"),
        set: object_in(properties, "$group_set").to_properties(),
        timestamp: event.timestamp,
    })
}

/// JSON text of a person's properties after the event's own `$set`.
pub fn person_json(properties: &Properties, set: &Properties) -> String {
    let mut out = String::from("{");
    let own = properties.iter().filter(|(key, _)| !set.contains_key(*key));
    for (n, (key, value)) in own.chain(set).enumerate() {
        if n > 0 {
            out.push(',');
        }
        out.push_str(&quoted(key));
        out.push(':');
        out.push_str(&value.to_string());
    }
    out.push('}');
    out
}
