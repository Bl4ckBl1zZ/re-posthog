//! Properties of an event that capture itself reads.

use std::borrow::Cow;

use serde_json::value::RawValue;
use uuid::{Builder, Uuid};

use crate::json;

/// Of keys that are there twice, the last one counts, as in PostHog.
#[derive(Default)]
pub struct Properties<'a> {
    pub token: Option<&'a RawValue>,
    pub distinct_id: Option<&'a RawValue>,
    pub cookieless_mode: Option<&'a RawValue>,
    pub ignore_sent_at: Option<&'a RawValue>,
    pub capture_internal: bool,
    pub set: Option<&'a RawValue>,
    pub set_once: Option<&'a RawValue>,
    pub lib: Option<&'a RawValue>,
    pub lib_version: Option<&'a RawValue>,
    heatmap_data: bool,
    previous_path: bool,
    current_url: bool,
}

impl<'a> Properties<'a> {
    pub fn read(object: Option<&'a RawValue>) -> Self {
        let mut found = Self::default();
        let Some(object) = object else { return found };
        json::each(object, |key, value| {
            let Some(key) = json::string(key) else { return };
            match &*key {
                "token" => found.token = Some(value),
                "distinct_id" => found.distinct_id = Some(value),
                "$cookieless_mode" => found.cookieless_mode = Some(value),
                "$ignore_sent_at" => found.ignore_sent_at = Some(value),
                "capture_internal" => found.capture_internal = true,
                "$set" => found.set = Some(value),
                "$set_once" => found.set_once = Some(value),
                "$lib" => found.lib = Some(value),
                "$lib_version" => found.lib_version = Some(value),
                "$heatmap_data" => found.heatmap_data = true,
                "$prev_pageview_pathname" => found.previous_path = true,
                "$current_url" => found.current_url = true,
                _ => {}
            }
        });
        found
    }

    /// Clicks and scroll depth, which become an event of their own.
    pub fn has_heatmap(&self) -> bool {
        self.heatmap_data || (self.previous_path && self.current_url)
    }
}

/// Non-strings larger than this are no distinct ids. Reading them could use a lot of
/// memory.
const MAX_ID_JSON: usize = 64 * 1024;

/// The id as text, not yet cut. `None` for null.
pub fn id_text(raw: Option<&RawValue>) -> Option<Cow<'_, str>> {
    let raw = raw.filter(|raw| !json::is_null(raw))?;
    if let Some(text) = json::string(raw) {
        return Some(text);
    }
    if raw.get().len() > MAX_ID_JSON {
        return None;
    }
    // Written again, as PostHog does: keys sorted, `1e2` as `100.0`.
    let value: serde_json::Value = serde_json::from_str(raw.get()).ok()?;
    Some(value.to_string().into())
}

/// Without NUL and cut to 200 characters.
pub fn clean_id(id: &str) -> String {
    let chars = id.chars().take(200);
    chars
        .map(|c| if c == '\0' { '\u{fffd}' } else { c })
        .collect()
}

/// Largest message that PostHog's producer takes (`message.max.bytes`).
const MAX_MESSAGE: usize = 1_000_000;
/// Everything in a message that does not depend on the event, about.
const MESSAGE_BYTES: usize = 650;

/// Whether PostHog refuses this event for its size. `parts` are the sizes of its
/// properties from [`json::wire_size`]. Names are there several times: in the message,
/// in the event inside of it, and in the key and the headers.
pub fn is_too_big(token: &str, name: &str, id: &str, parts: usize) -> bool {
    let names = 4 * token.len() + 3 * name.len() + 4 * id.len();
    parts + names + MESSAGE_BYTES > MAX_MESSAGE
}

/// A random uuid with the time in it.
pub fn new_uuid(time: chrono::DateTime<chrono::Utc>) -> Uuid {
    let millis = u64::try_from(time.timestamp_millis()).unwrap_or(0);
    Builder::from_unix_timestamp_millis(millis, &rand::random()).into_uuid()
}

/// A uuid for an event made from another one. It is the same when an SDK sends the
/// other one again.
pub fn derived_uuid(source: Uuid, name: &str, time: chrono::DateTime<chrono::Utc>) -> Uuid {
    let millis = match source.get_version_num() {
        7 => (source.as_u128() >> 80) as u64,
        _ => u64::try_from(time.timestamp_millis()).unwrap_or(0),
    };
    let hash = Uuid::new_v5(&source, name.as_bytes());
    let mut random = [0; 10];
    random.copy_from_slice(&hash.as_bytes()[..10]);
    Builder::from_unix_timestamp_millis(millis, &random).into_uuid()
}
