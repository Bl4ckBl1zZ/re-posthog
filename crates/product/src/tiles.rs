//! What dashboards can hold besides insights and texts: buttons, widgets, and groups of
//! tiles. In PostHog's format.

use app_core::error::ApiError;
use serde_json::{Map, Value, json};

use crate::http::Body;

const MAX_GROUPS: usize = 100;
fn invalid(detail: impl Into<String>) -> ApiError {
    ApiError::invalid("tiles", detail)
}

fn text<'a>(of: &'a Value, key: &str, max: usize) -> Result<Option<&'a str>, ApiError> {
    match &of[key] {
        Value::Null => Ok(None),
        Value::String(text) if text.chars().count() <= max => Ok(Some(text)),
        _ => Err(invalid(format!(
            "`{key}` must be a text with at most {max} characters."
        ))),
    }
}

fn choice<'a>(of: &'a Value, key: &str, all: &[&'a str]) -> Result<&'a str, ApiError> {
    match text(of, key, 100)? {
        None => Ok(all[0]),
        Some(value) if all.contains(&value) => Ok(value),
        Some(_) => Err(invalid(format!("`{key}` is not a valid choice."))),
    }
}

/// A web address, or a path of this site. Everything else, such as `javascript:`, would
/// run in the page. Browsers read `//` and `/\` as the address of another site.
fn is_address(url: &str) -> bool {
    let rest = ["https://", "http://"].iter().find_map(|start| {
        url.get(..start.len())?
            .eq_ignore_ascii_case(start)
            .then(|| &url[start.len()..])
    });
    let is_plain = !url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\');
    let has_host = |rest: &str| !rest.is_empty() && !rest.starts_with(['/', '?', '#']);
    is_plain && (rest.is_some_and(has_host) || (url.starts_with('/') && !url.starts_with("//")))
}

/// The `button_tile` of a tile as it is stored.
pub fn button(of: &Value) -> Result<Option<Value>, ApiError> {
    if of.is_null() {
        return Ok(None);
    }
    let url = text(of, "url", 2000)?.unwrap_or_default().trim();
    if !is_address(url) {
        return Err(invalid(
            "A button needs a web address, or a path that starts with /.",
        ));
    }
    let label = text(of, "text", 200)?.unwrap_or_default().trim();
    if label.is_empty() {
        return Err(invalid("A button needs a text."));
    }
    Ok(Some(json!({"url": url, "text": label,
        "placement": choice(of, "placement", &["left", "right"])?,
        "style": choice(of, "style", &["primary", "secondary"])?})))
}

/// The `widget` of a tile as it is stored: all of it for a new one, else what changes.
pub fn widget(of: &Value, is_new: bool) -> Result<Option<Value>, ApiError> {
    if of.is_null() {
        return Ok(None);
    }
    let mut out = Map::new();
    if is_new {
        let kind = text(of, "widget_type", 64)?;
        // Any name: dashboards from a newer PostHog have kinds that are not known here. They are
        // shown as such, and can be copied and kept in templates like the others.
        let is_name = |kind: &&str| {
            let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
            !kind.is_empty() && kind.chars().all(is_plain)
        };
        let kind = kind.filter(is_name);
        let kind = kind.ok_or_else(|| invalid("`widget_type` must be the name of a kind."))?;
        out.insert("widget_type".into(), kind.into());
    }
    for (key, max) in [("name", 400), ("description", 10_000)] {
        if is_new || of.get(key).is_some() {
            out.insert(key.into(), text(of, key, max)?.unwrap_or_default().into());
        }
    }
    match &of["config"] {
        Value::Null if is_new => _ = out.insert("config".into(), json!({})),
        Value::Null => {}
        config @ Value::Object(_) if config.to_string().len() <= 20_000 => {
            out.insert("config".into(), config.clone());
        }
        _ => return Err(invalid("The settings of a widget must be a small object.")),
    }
    Ok(Some(out.into()))
}

fn key(text: &str) -> Result<&str, ApiError> {
    let text = text.trim();
    if text.chars().count() > 100 {
        return Err(invalid("The key of a group can have 100 characters."));
    }
    Ok(text)
}

/// None: the tile stays in its group. Some(None): it leaves it.
pub fn group_key(tile: &Value) -> Result<Option<Option<&str>>, ApiError> {
    match tile.get("group_key") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(text)) => Ok(Some(Some(key(text)?).filter(|key| !key.is_empty()))),
        Some(_) => Err(invalid("`group_key` must be a text.")),
    }
}

fn groups(given: &Map<String, Value>) -> Result<Value, ApiError> {
    if given.len() > MAX_GROUPS {
        return Err(invalid("A dashboard can have 100 groups."));
    }
    let colors = ["blue", "purple", "green", "yellow", "orange", "red"];
    let mut out = Map::new();
    for (name, group) in given {
        let name = key(name)?;
        if name.is_empty() || !group.is_object() || out.contains_key(name) {
            return Err(invalid("Each group needs a key of its own, and an object."));
        }
        let color = match &group["color"] {
            Value::Null => Value::Null,
            _ => choice(group, "color", &colors)?.into(),
        };
        let mut kept = json!({"collapsed": group["collapsed"] == true, "color": color});
        if let Some(title) = text(group, "title", 200)?.filter(|title| !title.is_empty()) {
            kept["title"] = title.into();
        }
        out.insert(name.to_owned(), kept);
    }
    Ok(out.into())
}

/// What a request changes in the `customization` of a dashboard. `groups` replaces all
/// groups.
pub fn customization(body: &Body) -> Result<Option<Value>, ApiError> {
    let mut out = Map::new();
    let choices: [(&str, &str, &[&str]); 3] = [
        (
            "grid_spacing",
            "tile_spacing",
            &["tight", "condensed", "standard", "relaxed", "wide"],
        ),
        (
            "layout_compaction",
            "layout_compaction",
            &["vertical", "horizontal", "stable"],
        ),
        ("group_display", "group_display", &["sections", "tabs"]),
    ];
    for (field, stored, all) in choices {
        if let Some(value) = body.text(field, 20)? {
            if !all.contains(&value.as_str()) {
                return Err(ApiError::invalid(field, "Not a valid choice."));
            }
            out.insert(stored.into(), value.into());
        }
    }
    match body.0.get("groups") {
        None => {}
        Some(Value::Null) => _ = out.insert("groups".into(), json!({})),
        Some(Value::Object(given)) => _ = out.insert("groups".into(), groups(given)?),
        Some(_) => return Err(ApiError::invalid("groups", "An object is needed.")),
    }
    Ok((!out.is_empty()).then(|| out.into()))
}

/// The fields of a request that make this customization. For copies and templates, which
/// may hold anything.
pub fn as_fields(customization: &Value) -> Map<String, Value> {
    let fields = [
        ("grid_spacing", "tile_spacing"),
        ("layout_compaction", "layout_compaction"),
        ("group_display", "group_display"),
        ("groups", "groups"),
    ];
    let given = |(to, from): (&str, &str)| {
        let value = customization.get(from).filter(|value| !value.is_null())?;
        Some((to.to_owned(), value.clone()))
    };
    fields.into_iter().filter_map(given).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_of_buttons() {
        for good in [
            "https://example.com/a?b=c",
            "HTTP://example.com",
            "/insights/new",
        ] {
            assert!(is_address(good), "{good}");
        }
        let bad = [
            "",
            "example.com",
            "javascript:alert(1)",
            "//example.com",
            "/\\example.com",
            "https://",
            "https:///x",
            " https://example.com",
            "https://a b",
            "java\nscript:x",
            "ébc",
            "data:text/html,x",
        ];
        for bad in bad {
            assert!(!is_address(bad), "{bad}");
        }
    }

    #[test]
    fn groups_are_checked() {
        let read = |fields: Value| {
            let Value::Object(fields) = fields else {
                panic!("an object")
            };
            customization(&Body(fields))
        };
        let made =
            read(json!({"group_display": "tabs", "groups": {" a ": {"title": "A", "x": 1}}}));
        let want = json!({"group_display": "tabs",
            "groups": {"a": {"title": "A", "collapsed": false, "color": null}}});
        assert_eq!(made.ok().flatten(), Some(want));
        for bad in [
            json!({"group_display": "list"}),
            json!({"groups": {"": {}}}),
            json!({"groups": {"a": {"color": "url(x)"}}}),
            json!({"groups": {"a": {}, " a": {}}}),
            json!({"groups": []}),
        ] {
            assert!(read(bad.clone()).is_err(), "{bad}");
        }
        assert!(read(json!({"name": "x"})).is_ok_and(|made| made.is_none()));
    }
}
