//! What may be stored: text and numbers that Postgres can hold and give back
//! unchanged, ids that can be merged, and the size of properties.

use app_core::persons::{MAX_ID_CHARS, MAX_PROPERTIES_BYTES, Properties, weight};
use chrono::{DateTime, Datelike, Utc};
use serde_json::{Number, Value};

/// A person that is already above the limit is cut down to this, as in PostHog.
const TRIM_TO: usize = 512 * 1024;

/// Deeper values become null. serde reads 128 levels, and what we store the
/// properties in needs a few.
const MAX_DEPTH: usize = 100;

/// Ids that stand for many people, in any case. Also with quotes around them.
const ILLEGAL_ANY_CASE: [&str; 10] = [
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
/// The same, only as written.
const ILLEGAL: [&str; 7] = [
    "[object Object]",
    "NaN",
    "None",
    "none",
    "null",
    "0",
    "$posthog_cookieless",
];

/// Change too often to be worth a write on their own. They are stored together with
/// the next change that is.
const VOLATILE: &[&str] = &[
    "$browser",
    "$browser_version",
    "$current_url",
    "$device_type",
    "$geoip_accuracy_radius",
    "$geoip_city_confidence",
    "$geoip_country_confidence",
    "$geoip_latitude",
    "$geoip_longitude",
    "$geoip_postal_code",
    "$geoip_postal_code_confidence",
    "$geoip_subdivision_1_code",
    "$geoip_subdivision_1_confidence",
    "$geoip_subdivision_1_name",
    "$geoip_subdivision_2_code",
    "$geoip_subdivision_2_confidence",
    "$geoip_subdivision_2_name",
    "$geoip_subdivision_3_code",
    "$geoip_subdivision_3_name",
    "$geoip_time_zone",
    "$os",
    "$os_name",
    "$os_version",
    "$pathname",
    "$raw_user_agent",
    "$referrer",
    "$referring_domain",
    "$screen_height",
    "$screen_width",
    "$viewport_height",
    "$viewport_width",
];

/// Never removed to make a person smaller. The volatile ones are not either.
const PROTECTED: &[&str] = &[
    "$anon_distinct_id",
    "$app_build",
    "$app_name",
    "$app_namespace",
    "$app_version",
    "$device_id",
    "$fbc",
    "$host",
    "$initial_referrer",
    "$initial_referring_domain",
    "$initial_utm_campaign",
    "$initial_utm_content",
    "$initial_utm_medium",
    "$initial_utm_source",
    "$initial_utm_term",
    "$pageview_id",
    "$session_id",
    "$user_id",
    "$window_id",
    "_kx",
    "bfcid",
    "dclid",
    "email",
    "epik",
    "fbclid",
    "gad_source",
    "gbraid",
    "gclid",
    "gclsrc",
    "igshid",
    "irclid",
    "li_fat_id",
    "mc_cid",
    "msclkid",
    "name",
    "oppref",
    "qclid",
    "rdt_cid",
    "sccid",
    "ttclid",
    "twclid",
    "utm_campaign",
    "utm_content",
    "utm_medium",
    "utm_name",
    "utm_source",
    "utm_term",
    "wbraid",
];

pub(crate) fn is_volatile(key: &str) -> bool {
    VOLATILE.contains(&key)
}

fn can_trim(key: &str) -> bool {
    !PROTECTED.contains(&key) && (!VOLATILE.contains(&key) || key.starts_with("$geoip_"))
}

/// The id cannot take part in a merge.
pub(crate) fn is_illegal(id: &str) -> bool {
    if id.trim().is_empty() || is_long(id) {
        return true;
    }
    let bare = ['\'', '"'].iter().find_map(|&quote| {
        let inner = id.strip_prefix(quote)?.strip_suffix(quote)?;
        (!inner.is_empty()).then_some(inner)
    });
    let bare = bare.unwrap_or(id);
    ILLEGAL.contains(&bare) || ILLEGAL_ANY_CASE.contains(&bare.to_lowercase().as_str())
}

pub(crate) fn clean(text: &str) -> String {
    text.replace('\0', "\u{fffd}")
}

/// Does not fit in an index, so it is not stored.
pub(crate) fn is_long(id: &str) -> bool {
    id.len() > MAX_ID_CHARS && id.chars().count() > MAX_ID_CHARS
}

/// Makes sure that Postgres stores the properties and gives them back unchanged.
pub(crate) fn clean_all(properties: Properties) -> Properties {
    clean_object(properties, MAX_DEPTH)
}

fn clean_object(properties: Properties, depth: usize) -> Properties {
    let clean = |(key, value)| (clean_text(key), clean_value(value, depth - 1));
    properties.into_iter().map(clean).collect()
}

fn clean_text(text: String) -> String {
    if text.contains('\0') {
        clean(&text)
    } else {
        text
    }
}

fn clean_value(value: Value, depth: usize) -> Value {
    match value {
        Value::Array(_) | Value::Object(_) if depth == 0 => Value::Null,
        Value::String(text) => Value::String(clean_text(text)),
        Value::Array(items) => {
            let items = items.into_iter().map(|item| clean_value(item, depth - 1));
            items.collect()
        }
        Value::Object(properties) => Value::Object(clean_object(properties, depth)),
        Value::Number(number) => Value::Number(clean_number(number)),
        other => other,
    }
}

/// Postgres writes numbers without exponent. A whole number comes back as an
/// integer, and serde refuses to read one close to the largest float.
fn clean_number(number: Number) -> Number {
    let Some(float) = number.as_f64().filter(|_| number.is_f64()) else {
        return number;
    };
    // 2^63: the integers below it that are floats fit in both integer types.
    if float.fract() == 0.0 && float.abs() < 9_223_372_036_854_775_808.0 {
        return Number::from(float as i64);
    }
    Number::from_f64(float.clamp(-1e307, 1e307)).unwrap_or(number)
}

/// Postgres has microseconds, and ends before chrono does.
pub(crate) fn clean_time(time: DateTime<Utc>) -> DateTime<Utc> {
    let time = match time.year() {
        ..1 => DateTime::from_timestamp(-62_135_596_800, 0),
        10_000.. => DateTime::from_timestamp(253_402_300_799, 0),
        _ => DateTime::from_timestamp_micros(time.timestamp_micros()),
    };
    time.unwrap_or_default()
}

/// Bytes of memory that count as one byte of text where persons are divided into parts.
pub(crate) const WEIGHT: usize = 13;

/// A value that takes more memory than this can count as more than its text.
const HEAVY: usize = 64 << 10;
/// From how many bytes of memory for each byte of text it does. Lists of ordinary objects take less.
const MAX_WEIGHT: usize = 40;

/// Bytes of one property in JSON text. They add up, so a total can be kept current. Values like
/// `[{"":0},{"":0}]` count as longer, since they take almost a hundred times their text in memory.
pub(crate) fn size_of(key: &str, value: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    // With a colon and a comma.
    let mut count = Count(2);
    // Neither can fail: the writer does not, and the keys are text.
    let _ = serde_json::to_writer(&mut count, key);
    let _ = serde_json::to_writer(&mut count, value);
    match weight(value) {
        weight if weight > HEAVY => count.0.max(weight / MAX_WEIGHT),
        _ => count.0,
    }
}

pub(crate) fn size_all(properties: &Properties) -> usize {
    let sizes = properties.iter().map(|(key, value)| size_of(key, value));
    1 + sizes.sum::<usize>()
}

/// Removes properties for which `may_go` holds until the rest is small enough:
/// first in alphabetical order without the protected ones, as in PostHog, and then
/// the largest ones.
pub(crate) fn trim(properties: &mut Properties, may_go: impl Fn(&str) -> bool) {
    let mut left = size_all(properties);
    let sizes = properties
        .iter()
        .map(|(key, value)| (size_of(key, value), key.clone()));
    let mut keys: Vec<_> = sizes.filter(|(_, key)| may_go(key)).collect();
    keys.sort_unstable_by(|a, b| a.1.cmp(&b.1));
    keys.retain(|(size, key)| {
        let goes = left > TRIM_TO && can_trim(key);
        if goes {
            properties.remove(key);
            left -= size;
        }
        !goes
    });
    keys.sort_unstable();
    while left > MAX_PROPERTIES_BYTES
        && let Some((size, key)) = keys.pop()
    {
        properties.remove(&key);
        left -= size;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn illegal_ids() {
        for id in [
            "",
            "  ",
            "Anonymous",
            "GUEST",
            "'null'",
            "\"undefined\"",
            "NaN",
            "0",
            "'0'",
            "[object Object]",
            "\"EMAIL\"",
            "$posthog_cookieless",
        ] {
            assert!(is_illegal(id), "{id:?}");
        }
        for id in [
            "nan",
            "NULL",
            "00",
            "anonymous1",
            "'",
            "''",
            "\"x'",
            "a@b.example",
        ] {
            assert!(!is_illegal(id), "{id:?}");
        }
        assert!(is_illegal(&"ü".repeat(401)));
        assert!(!is_illegal(&"ü".repeat(400)));
    }

    #[test]
    fn numbers_survive_postgres() {
        let clean = |value: Value| clean_value(value, 1).to_string();
        assert_eq!(clean(json!(1e17)), "100000000000000000");
        assert_eq!(clean(json!(-0.0)), "0");
        assert_eq!(clean(json!(1.5)), "1.5");
        assert_eq!(clean(json!(1.7e308)), "1e+307");
        assert_eq!(clean(json!(u64::MAX)), u64::MAX.to_string());
    }

    #[test]
    fn trimming_keeps_what_matters() {
        let big = "x".repeat(300_000);
        let mut properties = json!({"a": big, "b": big, "email": big, "c": 1});
        let properties = properties.as_object_mut().unwrap();
        trim(properties, |_| true);
        let keys: Vec<_> = properties.keys().collect();
        assert_eq!(keys, ["c", "email"]);
        properties.insert("name".into(), "x".repeat(400_000).into());
        trim(properties, |_| true);
        assert!(!properties.contains_key("name"), "if nothing else helps");
        assert!(properties.contains_key("email"));
    }

    #[test]
    fn sizes_are_those_of_the_text() {
        let properties = json!({"a\n": [1, "ü\u{1}"], "b": {"c": null}, "d": 1.25});
        let size = size_all(properties.as_object().unwrap());
        assert_eq!(size, properties.to_string().len());

        // Also a long list of small objects, but not one that is made to take memory.
        let list = json!({"list": vec![json!({"id": 123_456, "name": "a name", "n": 1}); 9_000]});
        let size = size_all(list.as_object().unwrap());
        assert_eq!(size, list.to_string().len());
        let list = json!({"list": vec![json!({"": 0}); 40_000]});
        assert!(size_all(list.as_object().unwrap()) > MAX_PROPERTIES_BYTES);
    }

    #[test]
    fn deep_values_can_be_read_back() {
        let mut deep = json!(1);
        for level in 0..500 {
            deep = if level % 2 == 0 {
                json!([deep])
            } else {
                json!({"k": deep})
            };
        }
        let clean = clean_all(Properties::from_iter([("deep".to_owned(), deep)]));
        let text = serde_json::to_string(&clean).unwrap();
        assert_eq!(serde_json::from_str::<Properties>(&text).unwrap(), clean);
        assert!(text.contains("null"));
    }

    #[test]
    fn times() {
        let far = DateTime::<Utc>::MAX_UTC;
        assert_eq!(clean_time(far).year(), 9999);
        assert_eq!(clean_time(DateTime::<Utc>::MIN_UTC).year(), 1);
    }
}
