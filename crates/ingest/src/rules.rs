//! What an event means: the rules of PostHog's ingestion for one event.
//!
//! [`skip`] decides whether an event is stored, and [`build`] makes its row and the
//! change to its person. Both depend only on their arguments, so a batch that is
//! done again after a crash gives the same result.

use std::collections::HashMap;

use app_core::event::CapturedEvent;
use app_core::event_filter::EventFilter;
use app_core::geoip::GeoIp;
use app_core::json::weight;
use app_core::persons::{
    GroupChange, MAX_ID_CHARS, Merge, MergeKind, PersonChange, Properties, Unread,
};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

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
    Filtered,
    PersonProcessingDisabled,
    NotAllowedWithoutPerson,
    InvalidGroupSet,
    DistinctIdTooLong,
    GroupKeyTooLong,
    GroupTypeTooLong,
    /// Heatmaps are not stored yet.
    Heatmap,
    ClientWarning,
    /// Capture has refused these, and says so with a notice.
    TooBig,
    AiRefused,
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
            Self::Filtered => "event_filter",
            Self::PersonProcessingDisabled => "event_dropped_person_processing_disabled",
            Self::NotAllowedWithoutPerson => "invalid_event_when_process_person_profile_is_false",
            Self::InvalidGroupSet => "invalid_group_set",
            Self::DistinctIdTooLong => "skipping_event_invalid_distinct_id",
            Self::GroupKeyTooLong => "group_key_too_long",
            Self::GroupTypeTooLong => "group_type_too_long",
            Self::Heatmap => "heatmap_not_stored",
            Self::ClientWarning => "client_ingestion_warning",
            Self::TooBig => "event_too_big",
            Self::AiRefused => "ai_event_refused",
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
    /// Batches from before there was one do not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<EventFilter>,
    pub timezone: String,
}

const MAX_NAME: usize = 200;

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

/// Exceptions come by another way in PostHog, which looks the person up, whatever the
/// event or the team say about persons, and never changes it. The same goes for the
/// group types: none is made.
pub fn only_reads(event: &CapturedEvent) -> bool {
    event.event == "$exception"
}

/// Whether the event has a person, and may create or change it if it does not
/// [only read](only_reads) it.
fn processes_person(event: &CapturedEvent, properties: &Object<'_>, rules: &Rules) -> bool {
    if only_reads(event) {
        return !event.skip_person_processing;
    }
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
        CapturedEvent::REFUSED => {
            return Some(match properties.get("reason") {
                Some("\"event_too_big\"") => Skip::TooBig,
                _ => Skip::AiRefused,
            });
        }
        "$$heatmap" => return Some(Skip::Heatmap),
        _ => {}
    }
    if let Some(filter) = &rules.filter
        && filter.matches(&event.event, &event.distinct_id)
    {
        return Some(Skip::Filtered);
    }
    if too_long(&event.distinct_id) {
        return Some(Skip::DistinctIdTooLong);
    }
    let is_group = event.event == "$groupidentify";
    if is_group {
        let limits = [
            ("$group_key", Skip::GroupKeyTooLong),
            ("$group_type", Skip::GroupTypeTooLong),
        ];
        for (key, skip) in limits {
            // The length that JavaScript sees.
            let is_long = |raw: &str| text_of(raw).encode_utf16().count() > MAX_ID_CHARS;
            let raw = properties.get(key).filter(|raw| raw.len() > MAX_ID_CHARS);
            if raw.is_some_and(is_long) {
                return Some(skip);
            }
        }
    }
    // Zero counts as not set, as in PostHog.
    if let Some(limit) = rules
        .drop_events_older_than_seconds
        .filter(|limit| *limit != 0)
    {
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
pub fn group_types(event: &CapturedEvent, properties: &Object<'_>, rules: &Rules) -> Vec<String> {
    if !processes_person(event, properties, rules) {
        return vec![];
    }
    let mut types = vec![];
    let groups = groups_in(properties);
    types.extend(groups.iter().map(|(kind, _)| kind.to_owned()));
    if event.event == "$groupidentify" && is_truthy(properties.get("$group_type")) {
        types.extend(properties.get("$group_type").map(text_of));
    }
    types
}

/// The groups of the event. A project has five types at most, so nobody means it if there are tens
/// of thousands. None of them counts then: their names alone could fill the memory.
fn groups_in<'a>(properties: &'a Object<'_>) -> Object<'a> {
    let raw = properties.get("$groups");
    let raw = raw.filter(|raw| weight(raw) <= MAX_GROUPS);
    let groups = raw.and_then(|raw| Object::parse(raw).ok());
    groups.unwrap_or_default()
}

fn too_long(id: &str) -> bool {
    id.len() > MAX_ID_CHARS && id.chars().count() > MAX_ID_CHARS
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
    /// JSON, since those of a whole batch are held at once. Empty if it is too large for a person.
    pub set: String,
    /// `None`: the event stays without a person, or only reads it.
    pub change: Option<PersonChange>,
    /// There was a change, which the caller has taken.
    pub has_person: bool,
    /// The person is looked up and stays as it is.
    pub reads_person: bool,
    /// The team wants no persons, so an event is never upgraded to one.
    pub person_opt_out: bool,
    pub group: Option<GroupChange>,
    /// What was wrong with the event, though it is stored. Names of warnings.
    pub notices: Vec<&'static str>,
}

/// Bytes in memory from which a change stays a text: see [`Unread`]. A batch has at most 10,000
/// events, so what is read early has a limit too.
const HEAVY: usize = 8 << 10;

/// Bytes in memory from which a change is never read. A person takes less, so almost none of them
/// could be stored. AI events can have 12 MB, which would become a gigabyte.
const TOO_LARGE: usize = 96 << 20;

/// The same for the groups of one event.
const MAX_GROUPS: usize = 8 << 20;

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
    let profile = properties.get("$process_person_profile").map(str::to_owned);
    let mut distinct_id = event.distinct_id.replace('\0', "\u{fffd}");
    // Not even their names are looked at then: a million of them take 400 MB.
    let sent = ["$set", "$set_once", "$unset"].map(|key| properties.get(key).map_or(0, weight));
    let is_too_large = sent.iter().sum::<usize>() > TOO_LARGE;
    let (mut set, mut set_once) = match is_too_large {
        true => (Object::default(), Object::default()),
        false => (
            object_in(&properties, "$set"),
            object_in(&properties, "$set_once"),
        ),
    };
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
        for (key, object) in [("$set", &set), ("$set_once", &set_once)] {
            if is_too_large {
                // Nobody has looked for what must not be stored.
                properties.remove(key);
            } else if properties.contains(key) {
                properties.set_raw(key, object.to_json());
            }
        }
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
    let reads_person = process && only_reads(event);
    let changes_person = process && !reads_person;
    if changes_person {
        copy_to_person(&properties, &mut set, &mut set_once, is_server);
        for (key, object) in [("$set", &set), ("$set_once", &set_once)] {
            if !is_too_large && object.iter().next().is_some() {
                properties.set_raw(key, object.to_json());
            }
        }
    }
    if !changes_person {
        let keys = ["$set", "$set_once", "$unset"];
        for key in &keys[..if reads_person { 2 } else { 3 }] {
            properties.remove(key);
        }
        set = Object::default();
        set_once = Object::default();
    }
    if reads_person {
        // It stays as it was sent.
    } else if process {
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

    let set_json = set.to_json();
    let once_json = set_once.to_json();
    let unset_weight = properties.get("$unset").map_or(0, weight);
    let set_weight = weight(&set_json) + weight(&once_json) + unset_weight;
    let is_too_large = is_too_large || set_weight > TOO_LARGE;
    let unset = if changes_person && !is_too_large {
        unset_keys(&properties)
    } else {
        vec![]
    };
    let has_change = !event.skip_person_processing && !reads_person;
    let change = has_change.then(|| {
        let merge = process
            .then(|| merge(event, &properties, &distinct_id))
            .flatten();
        // PostHog marks the person also when the merge is then refused because the
        // source is identified, but not if one of the ids is no real id.
        let is_id = |id: &str| !is_illegal(id);
        let identify = merge.as_ref().is_some_and(|merge| {
            merge.source != distinct_id && is_id(&merge.source) && is_id(&distinct_id)
        });
        let nothing = || (Properties::new(), Properties::new(), vec![]);
        let ((set, mut once, unset), unread) = if is_too_large {
            (nothing(), Some(Unread::TooLarge))
        } else if set_weight > HEAVY {
            let unread = Unread::Text {
                set: set_json.clone(),
                set_once: once_json,
                unset: serde_json::to_string(&unset).unwrap_or_default(),
            };
            (nothing(), Some(unread))
        } else {
            let read = (set.to_properties(), set_once.to_properties(), unset);
            (read, None)
        };
        once.retain(|key, _| !set.contains_key(key));
        PersonChange {
            distinct_id: distinct_id.clone(),
            event_uuid: event.uuid,
            timestamp: event.timestamp,
            process,
            merge,
            identify,
            force: matches!(
                &*event.event,
                "$set" | "$identify" | "$create_alias" | "$merge_dangerously"
            ),
            set,
            set_once: once,
            unset,
            unread,
        }
    });
    let mut notices = vec![];
    if process && !reads_person && profile.is_some_and(|raw| raw != "true") {
        notices.push("invalid_process_person_profile");
    }
    // Capture has corrected the time already.
    let wrong = event
        .sent_at
        .map(|sent| (event.received_at - sent).num_minutes().abs() >= 60);
    if wrong == Some(true) {
        notices.push("client_clock_wrong");
    }
    look(&properties);
    Built {
        event: event_name(event).into(),
        distinct_id,
        timestamp: event.timestamp,
        session_id: properties
            .get("$session_id")
            .filter(|raw| *raw != "null")
            .map(text_of)
            .unwrap_or_default(),
        properties: properties.to_json(),
        elements_chain,
        groups,
        set: match is_too_large {
            true => "{}".into(),
            false => set_json,
        },
        has_person: change.is_some(),
        reads_person,
        person_opt_out: rules.person_processing_opt_out,
        change,
        group,
        notices,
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
    let raw = properties.get("$unset").unwrap_or_default();
    // Not as a `Value`, which can take a hundred times the memory of its text.
    if raw.starts_with('[') {
        let keys: Vec<&RawValue> = serde_json::from_str(raw).unwrap_or_default();
        let texts = keys.iter().filter(|key| key.get().starts_with('"'));
        return texts
            .filter_map(|key| serde_json::from_str(key.get()).ok())
            .collect();
    }
    let keys = Object::parse(raw).unwrap_or_default();
    keys.iter().map(|(key, _)| key.to_owned()).collect()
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
    const EXACT: [&str; 7] = [
        "[object Object]",
        "NaN",
        "None",
        "none",
        "null",
        "0",
        "$posthog_cookieless",
    ];
    let unquoted = ['\'', '"'].into_iter().find_map(|quote| {
        let inner = id.strip_prefix(quote)?.strip_suffix(quote)?;
        Some(inner)
    });
    let bare = unquoted.unwrap_or(id);
    id.trim().is_empty()
        || id.contains('\0')
        || too_long(id)
        || EXACT.contains(&bare)
        || ANY_CASE
            .iter()
            .any(|illegal| illegal.eq_ignore_ascii_case(bare))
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
    let known: Vec<_> = {
        let groups = groups_in(properties);
        let known = groups.iter().filter_map(|(kind, key)| {
            let column = GROUP_KEYS[usize::from(index(kind)?)];
            Some((column, key.to_owned()))
        });
        known.collect()
    };
    for (column, key) in known {
        properties.set_raw(column, key);
    }
    let given = |key: &str| properties.get(key).filter(|raw| is_truthy(Some(raw)));
    if event.event != "$groupidentify" {
        return None;
    }
    let (kind, key) = (given("$group_type")?, given("$group_key")?);
    let set = object_in(properties, "$group_set");
    let json = set.to_json();
    let (set, unread) = match weight(&json) {
        // The group is there, but gets nothing.
        TOO_LARGE.. => (Properties::new(), None),
        HEAVY.. => (Properties::new(), Some(json)),
        _ => (set.to_properties(), None),
    };
    Some(GroupChange {
        type_index: index(&text_of(kind))?,
        key: text_of(key).replace('\0', "\u{fffd}"),
        set,
        unread,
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

#[cfg(test)]
mod tests {
    //! The cases follow PostHog's own tests, with other data.

    use super::*;
    use app_core::testing::FakeGeoIp;
    use serde_json::{Value, json};
    use uuid::Uuid;

    fn rules() -> Rules {
        Rules {
            anonymize_ips: false,
            person_processing_opt_out: false,
            cookieless_enabled: true,
            drop_events_older_than_seconds: None,
            filter: None,
            timezone: "UTC".into(),
        }
    }

    fn event(name: &str, properties: &Value) -> CapturedEvent {
        CapturedEvent {
            token: "t".into(),
            uuid: Uuid::from_u128(7),
            event: name.into(),
            distinct_id: "user".into(),
            timestamp: "2026-06-15T12:00:00.123456Z".parse().unwrap(),
            received_at: "2026-06-15T12:00:01Z".parse().unwrap(),
            sent_at: None,
            ip: None,
            historical_migration: false,
            skip_person_processing: false,
            properties: RawValue::from_string(properties.to_string()).unwrap(),
        }
    }

    fn build_with(event: &CapturedEvent, rules: &Rules, cookieless: Option<&Ids>) -> Built {
        let types = HashMap::from([
            ("company".to_owned(), Some(0)),
            ("project".to_owned(), Some(3)),
            ("sixth".to_owned(), None),
        ]);
        let around = Surroundings {
            rules,
            geoip: &FakeGeoIp,
            group_types: &types,
            cookieless,
        };
        let properties = Object::parse(event.properties.get()).unwrap();
        assert_eq!(skip(event, &properties, rules), None);
        build(event, properties, &around, |_| {})
    }

    fn built(name: &str, properties: &Value) -> Built {
        build_with(&event(name, properties), &rules(), None)
    }

    fn stored(built: &Built) -> Value {
        serde_json::from_str(&built.properties).unwrap()
    }

    fn change(built: &Built) -> &PersonChange {
        built.change.as_ref().unwrap()
    }

    fn skipped(event: &CapturedEvent, rules: &Rules) -> Option<Skip> {
        skip(
            event,
            &Object::parse(event.properties.get()).unwrap(),
            rules,
        )
    }

    #[test]
    fn the_visitor_is_copied_to_the_person() {
        let built = built(
            "$pageview",
            &json!({"$browser": "Firefox", "$current_url": "https://a.example/", "utm_source": null,
                "gclid": "g", "other": 1, "$set": {"$browser": "mine", "plan": "pro"},
                "$set_once": {"$initial_gclid": "first", "plan": "free"}}),
        );
        let set = json!({"$browser": "mine", "plan": "pro", "$current_url": "https://a.example/",
            "utm_source": null, "gclid": "g"});
        let once = json!({"$initial_gclid": "first", "$initial_browser": "Firefox",
            "$initial_current_url": "https://a.example/"});
        let change = change(&built);
        assert_eq!(Value::from(change.set.clone()), set);
        assert_eq!(
            Value::from(change.set_once.clone()),
            once,
            "without what $set has"
        );
        assert!(change.process && change.merge.is_none() && !change.identify);
        assert_eq!(stored(&built)["$set"], set);
        assert_eq!(stored(&built)["$set_once"]["plan"], "free");
        assert_eq!(
            serde_json::from_str::<Properties>(&built.set).unwrap(),
            change.set
        );
    }

    #[test]
    fn os_name_is_another_name_for_os() {
        let sets = |properties: Value| {
            let built = built("e", &properties);
            let change = change(&built);
            (
                json!([change.set, change.set_once]),
                stored(&built)["$os"].clone(),
            )
        };
        let (sets_, os) = sets(json!({"$os_name": "iOS"}));
        assert_eq!(sets_, json!([{"$os": "iOS"}, {"$initial_os": "iOS"}]));
        assert_eq!(os, "iOS");
        let (sets_, os) = sets(json!({"$os_name": "iOS", "$os": "other"}));
        assert_eq!(sets_, json!([{"$os": "other"}, {"$initial_os": "other"}]));
        assert_eq!(os, "other");
        // The system of a server.
        let server =
            json!({"$is_server": true, "$os": "Linux", "$os_version": "6", "$os_name": "L"});
        let (sets_, _) = sets(server);
        assert_eq!(sets_, json!([{"$os_name": "L"}, {"$initial_os_name": "L"}]));
    }

    #[test]
    fn malformed_person_properties_do_no_harm() {
        let built = built(
            "e",
            &json!({"$set": "text", "$set_once": [1], "$unset": 5, "$os": "x"}),
        );
        assert_eq!(Value::from(change(&built).set.clone()), json!({"$os": "x"}));
        assert!(change(&built).unset.is_empty());
    }

    #[test]
    fn unset_is_a_list_or_an_object() {
        for (unset, expected) in [
            (json!(["a", 1, "b"]), vec!["a", "b"]),
            (json!({"a": 0, "b": 0}), vec!["a", "b"]),
            (json!(null), vec![]),
        ] {
            assert_eq!(
                change(&built("$set", &json!({"$unset": unset}))).unset,
                expected
            );
        }
    }

    /// Eight events of 1 MB took more memory than the server has, again after each start.
    #[test]
    fn many_small_values_stay_a_text() {
        let list = |n: usize| json!(vec![json!({"": 0}); n]);
        let deep = (0..120).fold(json!(1), |inner, _| json!([inner]));
        let set = json!({"a": list(100), "deep": deep, "$browser": "x"});
        let once = json!({"b": list(3), "$browser": "not this one"});
        let unset = ["c", "d\n"];
        let properties = json!({"$set": set, "$set_once": once, "$unset": unset, "$os": list(50)});
        let built = built("$set", &properties);
        let large = change(&built);
        assert!(large.set.is_empty() && large.set_once.is_empty());
        assert!(large.unset.is_empty());
        let read = large.read();
        assert_eq!(read.unset, unset);
        assert_eq!(read.set["a"], set["a"]);
        assert_eq!(read.set["deep"], set["deep"]);
        assert_eq!(read.set["$os"], list(50));
        assert_eq!(read.set_once["b"], list(3));
        assert_eq!(read.set_once["$initial_os"], list(50));
        assert!(!read.set_once.contains_key("$browser"));
        assert_eq!(stored(&built)["$set"], Value::from(read.set.clone()));
        // Exactly what a small one gives.
        assert_eq!(Object::parse(&built.set).unwrap().to_properties(), read.set);

        let group = json!({"$group_type": "company", "$group_key": "a", "$group_set": set});
        let group = self::built("$groupidentify", &group).group.unwrap();
        assert!(group.set.is_empty());
        assert_eq!(Value::from(group.read()), set);
    }

    #[test]
    fn exceptions_only_read_the_person() {
        for profile in [json!(null), json!(false)] {
            let built = built(
                "$exception",
                &json!({"$set": {"a": 1}, "$set_once": {"c": 1}, "$unset": ["b"], "$os": "x",
                    "$browser": "y", "$process_person_profile": profile}),
            );
            assert!(built.reads_person && !built.has_person && built.change.is_none());
            assert_eq!(built.set, "{}", "the event does not show them");
            let properties: Value = serde_json::from_str(&built.properties).unwrap();
            assert!(properties.get("$set").is_none() && properties.get("$set_once").is_none());
            assert_eq!(properties["$unset"], json!(["b"]));
            assert_eq!(properties["$process_person_profile"], profile);
        }
    }

    #[test]
    fn merges() {
        let merge = |name: &str, properties: Value| {
            let built = built(name, &properties);
            let change = built.change.unwrap();
            (
                change.merge.map(|merge| (merge.source, merge.kind)),
                change.identify,
            )
        };
        let anonymous = json!({"$anon_distinct_id": "anon"});
        let alias = json!({"alias": "anon"});
        let safe = (Some(("anon".to_owned(), MergeKind::Safe)), true);
        let force = (Some(("anon".to_owned(), MergeKind::Force)), true);
        assert_eq!(merge("$identify", anonymous.clone()), safe);
        assert_eq!(merge("$create_alias", alias.clone()), safe);
        assert_eq!(merge("$merge_dangerously", alias.clone()), force);
        let nothing = (None, false);
        assert_eq!(merge("$identify", json!({})), nothing);
        assert_eq!(
            merge("$identify", json!({"$anon_distinct_id": "user"})),
            nothing,
            "itself"
        );
        assert_eq!(merge("$identify", alias), nothing);
        assert_eq!(merge("$pageview", anonymous), nothing);
        for empty in [json!(""), json!(null), json!(0), json!(false)] {
            assert_eq!(merge("$create_alias", json!({"alias": empty})), nothing);
        }
        let number = (Some(("12".to_owned(), MergeKind::Safe)), true);
        assert_eq!(merge("$create_alias", json!({"alias": 12})), number);
        // The store refuses these, and the person is not identified by them.
        let null = (Some(("null".to_owned(), MergeKind::Safe)), false);
        assert_eq!(merge("$identify", json!({"$anon_distinct_id": null})), null);
    }

    #[test]
    fn ids_that_stand_for_many_people() {
        for id in [
            "anonymous",
            "ANONYMOUS",
            "Guest",
            "uNdEfInEd",
            "'true'",
            "\"id\"",
            "NaN",
            "None",
            "'null'",
            "0",
            "",
            "  ",
            "a\0b",
            "[object Object]",
            "$posthog_cookieless",
        ] {
            assert!(is_illegal(id), "{id:?}");
        }
        assert!(is_illegal(&"é".repeat(401)) && !is_illegal(&"é".repeat(400)));
        for id in ["nan", "user", "00", "anonymous1", "NULL", "'x'", "'"] {
            assert!(!is_illegal(id), "{id:?}");
        }
    }

    #[test]
    fn without_person_processing() {
        let properties = json!({"$process_person_profile": false, "$set": {"a": 1}, "$os": "x",
            "$set_once": {"b": 1}, "$unset": ["c"], "$groups": {"company": "acme"}, "$group_0": "y"});
        let built = built("$pageview", &properties);
        let expected =
            json!({"$process_person_profile": false, "$os": "x", "$groups": {"company": "acme"}});
        assert_eq!(stored(&built), expected);
        assert_eq!(built.groups, <[String; 5]>::default());
        let change = change(&built);
        assert!(!change.process && change.set.is_empty() && change.unset.is_empty());
        assert_eq!(built.set, "{}");
    }

    #[test]
    fn only_a_real_false_turns_persons_off() {
        for value in [json!(true), json!("false"), json!(0), json!(null)] {
            let built = built("e", &json!({"$process_person_profile": value}));
            assert!(change(&built).process, "{value}");
            assert_eq!(
                stored(&built),
                json!({}),
                "it is the default, so it is left out"
            );
            let expected: &[&str] = if value == true {
                &[]
            } else {
                &["invalid_process_person_profile"]
            };
            assert_eq!(built.notices, expected);
        }
    }

    #[test]
    fn events_about_persons_need_one() {
        let off = json!({"$process_person_profile": false});
        for name in [
            "$identify",
            "$create_alias",
            "$merge_dangerously",
            "$groupidentify",
        ] {
            let event = event(name, &off);
            assert_eq!(
                skipped(&event, &rules()),
                Some(Skip::NotAllowedWithoutPerson)
            );
        }
        let opted_out = Rules {
            person_processing_opt_out: true,
            ..rules()
        };
        let identify = event("$identify", &json!({}));
        assert_eq!(
            skipped(&identify, &opted_out),
            Some(Skip::PersonProcessingDisabled)
        );
        let page = event("$pageview", &json!({"$process_person_profile": true}));
        let built = build_with(&page, &opted_out, None);
        assert!(!change(&built).process && built.person_opt_out);
        assert_eq!(stored(&built), json!({"$process_person_profile": false}));
    }

    #[test]
    fn a_placeholder_id_is_stored_without_looking_for_a_person() {
        let mut event = event(
            "$identify",
            &json!({"$anon_distinct_id": "x", "$set": {"a": 1}}),
        );
        event.skip_person_processing = true;
        let built = build_with(&event, &rules(), None);
        assert!(built.change.is_none() && !built.has_person);
        let expected = json!({"$anon_distinct_id": "x", "$process_person_profile": false});
        assert_eq!(stored(&built), expected);
    }

    #[test]
    fn addresses_and_places() {
        let mut event = event("e", &json!({"$ip": ""}));
        event.ip = Some([203, 0, 113, 7].into());
        let built = build_with(&event, &rules(), None);
        let properties = stored(&built);
        assert_eq!(properties["$ip"], "203.0.113.7");
        assert_eq!(properties["$geoip_city_name"], "Berlin");
        assert_eq!(properties.get("$geoip_postal_code"), None);
        assert_eq!(properties["$set"]["$geoip_country_code"], "DE");
        assert_eq!(
            properties["$set"]["$geoip_postal_code"],
            Value::Null,
            "clears an older one"
        );
        assert_eq!(properties["$set_once"]["$initial_geoip_country_code"], "DE");

        let anonymous = Rules {
            anonymize_ips: true,
            ..rules()
        };
        let properties = stored(&build_with(&event, &anonymous, None));
        assert_eq!(properties.get("$ip"), None);
        assert_eq!(properties["$geoip_city_name"], "Berlin", "looked up before");

        event.properties = RawValue::from_string(
            json!({"$ip": "203.0.113.9", "$geoip_disable": true}).to_string(),
        )
        .unwrap();
        let properties = stored(&build_with(&event, &rules(), None));
        assert_eq!(
            properties,
            json!({"$ip": "203.0.113.9", "$geoip_disable": true})
        );
    }

    #[test]
    fn groups() {
        let groups = json!({"company": "acme", "project": 5, "sixth": "x", "unknown": "y"});
        let built = built("e", &json!({"$groups": groups}));
        assert_eq!(built.groups, ["acme", "", "", "5", ""]);
        assert_eq!(stored(&built)["$group_0"], "acme");
        assert_eq!(stored(&built)["$group_3"], 5);
        for odd in [json!("text"), json!(["a"]), json!(null)] {
            let built = self::built("e", &json!({"$groups": odd}));
            assert_eq!(built.groups, <[String; 5]>::default());
        }
    }

    #[test]
    fn group_identify() {
        let properties = |set: Value| {
            json!({"$group_type": "company", "$group_key": "acme", "$group_set": set, "$os": "x",
                "$set": {"a": 1}, "$groups": {"company": "acme"}})
        };
        let built = built("$groupidentify", &properties(json!({"size": 5})));
        let group = built.group.as_ref().unwrap();
        assert_eq!((group.type_index, group.key.as_str()), (0, "acme"));
        assert_eq!(Value::from(group.set.clone()), json!({"size": 5}));
        // The person gets what is in `$set`, as with any other event.
        assert!(change(&built).process);
        assert_eq!(change(&built).set.get("a"), Some(&json!(1)));
        assert_eq!(change(&built).set.get("size"), None);
        assert_eq!(stored(&built)["$set"]["a"], 1);

        let empty = self::built("$groupidentify", &properties(json!(null)));
        assert!(empty.group.unwrap().set.is_empty());
        for wrong in [json!("x"), json!(5), json!([1])] {
            let event = event("$groupidentify", &properties(wrong));
            assert_eq!(skipped(&event, &rules()), Some(Skip::InvalidGroupSet));
        }
        for (kind, key) in [
            (json!("sixth"), json!("k")),
            (json!("company"), json!("")),
            (json!(null), json!("k")),
        ] {
            let built = self::built(
                "$groupidentify",
                &json!({"$group_type": kind, "$group_key": key}),
            );
            assert!(built.group.is_none(), "but the event is stored");
        }
        assert_eq!(group.timestamp, event("e", &json!({})).timestamp);
        // As long as JavaScript finds them.
        for (kind, key, expected) in [
            ("x".repeat(400), "🦔".repeat(200), None),
            ("x".repeat(401), "k".into(), Some(Skip::GroupTypeTooLong)),
            ("x".into(), "k".repeat(401), Some(Skip::GroupKeyTooLong)),
            ("x".into(), "🦔".repeat(201), Some(Skip::GroupKeyTooLong)),
        ] {
            let mut properties = json!({"$group_type": kind, "$group_key": key});
            let skip = |properties: &Value| skipped(&event("$groupidentify", properties), &rules());
            assert_eq!(skip(&properties), expected);
            properties["$process_person_profile"] = json!(false);
            let without = expected.or(Some(Skip::NotAllowedWithoutPerson));
            assert_eq!(skip(&properties), without);
        }
    }

    #[test]
    fn old_events() {
        let dropped = |limit: i64, age_ms: i64| {
            let mut event = event("e", &json!({}));
            event.timestamp = event.received_at - chrono::Duration::milliseconds(age_ms);
            let rules = Rules {
                drop_events_older_than_seconds: Some(limit),
                ..rules()
            };
            skipped(&event, &rules) == Some(Skip::TooOld)
        };
        assert!(dropped(60, 60_001) && dropped(60, 86_400_000));
        assert!(!dropped(60, 60_000) && !dropped(60, -5000));
        assert!(!dropped(0, 86_400_000), "zero is no limit");
    }

    #[test]
    fn events_that_the_project_does_not_want() {
        let filter = json!({"type": "condition", "field": "event_name", "operator": "exact",
            "value": "$pageleave"});
        let rules = Rules {
            filter: EventFilter::parse(&filter),
            ..rules()
        };
        let skipped = |name: &str| skipped(&event(name, &json!({})), &rules);
        assert_eq!(skipped("$pageleave"), Some(Skip::Filtered));
        assert_eq!(skipped("$pageview"), None);
        // A batch keeps it, and one from before has none.
        let mut kept = serde_json::to_value(&rules).unwrap();
        assert_eq!(
            serde_json::from_value::<Rules>(kept.clone()).unwrap(),
            rules
        );
        kept.as_object_mut().unwrap().remove("filter");
        assert_eq!(serde_json::from_value::<Rules>(kept).unwrap().filter, None);
    }

    #[test]
    fn session_ids_names_and_leftovers() {
        let id = "0197C5A0-0000-7000-8000-00000000000A";
        let built = built(
            &"🦔".repeat(150),
            &json!({"$session_id": id, "ph_product_tours": [1], "$heatmap_data": {},
                "$elements_chain": "a:x"}),
        );
        assert_eq!(built.session_id, id.to_lowercase());
        assert_eq!(built.event, "🦔".repeat(100));
        assert_eq!(built.elements_chain, "a:x");
        assert_eq!(stored(&built), json!({"$session_id": id.to_lowercase()}));
        assert_eq!(
            self::built("e", &json!({"$session_id": "MINE"})).session_id,
            "MINE"
        );
        assert_eq!(
            self::built("e", &json!({"$session_id": null})).session_id,
            ""
        );
    }

    #[test]
    fn a_shown_survey_is_noted_on_the_person() {
        let built = built("survey shown", &json!({}));
        let expected = json!({"$survey_last_seen_date": "2026-06-15T12:00:00.123Z"});
        assert_eq!(Value::from(change(&built).set.clone()), expected);
    }

    #[test]
    fn nothing_that_identifies_a_cookieless_visitor_is_stored() {
        let ids = Ids {
            distinct_id: "cookieless_a".into(),
            device_id: "cookielessd_b".into(),
            session_id: "s".into(),
            replace: true,
        };
        let properties = json!({"$cookieless_mode": true, "$ip": "203.0.113.7",
            "$raw_user_agent": "agent", "$cookieless_extra": "e", "$device_id": null,
            "$set": {"$raw_user_agent": "agent"}, "$set_once": {"$initial_raw_user_agent": "agent"}});
        let mut event = event("$pageview", &properties);
        event.distinct_id = "$posthog_cookieless".into();
        event.ip = Some([203, 0, 113, 7].into());
        let built = build_with(&event, &rules(), Some(&ids));
        assert_eq!(built.distinct_id, "cookieless_a");
        assert_eq!(change(&built).distinct_id, "cookieless_a");
        let expected =
            json!({"$cookieless_mode": true, "$device_id": "cookielessd_b", "$session_id": "s"});
        let mut found = stored(&built);
        for key in ["$set", "$set_once"] {
            found.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(found, expected);
        assert!(!built.properties.contains("agent") && !built.properties.contains("203.0.113"));
        event.event = "$identify".into();
        event.distinct_id = "user".into();
        let ids = Ids {
            replace: false,
            ..ids
        };
        let built = build_with(&event, &rules(), Some(&ids));
        assert_eq!(built.distinct_id, "user");
        assert_eq!(
            change(&built).merge.as_ref().unwrap().source,
            "cookieless_a"
        );
    }

    #[test]
    fn the_event_shows_what_it_sets() {
        let person = json!({"a": 1, "b": 2}).as_object().unwrap().clone();
        let set = json!({"b": 3, "c": 4}).as_object().unwrap().clone();
        let shown: Value = serde_json::from_str(&person_json(&person, &set)).unwrap();
        assert_eq!(shown, json!({"a": 1, "b": 3, "c": 4}));
        assert_eq!(person_json(&Properties::new(), &Properties::new()), "{}");
    }
}
