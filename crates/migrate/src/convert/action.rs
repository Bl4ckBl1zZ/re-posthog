//! Actions: `posthog_action.steps_json`, before migration 0409 the rows of
//! `posthog_actionstep`. Rules: `ActionStep` in `products/actions/backend/facade/contracts.py`
//! and `steps_to_expr` in `posthog/hogql/property.py`.

use serde_json::{Map, Value};

use super::fields::{Fields, is_blank, put, unpack_noted};
use super::properties::{check_supported, entity};
use super::{Conversion, Notes, deep_failure, too_deep};

/// Columns of `posthog_actionstep` that are not part of a step.
const COLUMNS: &[&str] = &["id", "action_id", "action", "name", "created_at", "isNew"];

/// Gives the list of steps for `steps_json`. `legacy_steps` are the rows of
/// `posthog_actionstep` as JSON, in order of id; they count only if there is no
/// `steps_json`.
pub fn convert_action(steps_json: Option<&Value>, legacy_steps: &[Value]) -> Conversion {
    if steps_json.into_iter().chain(legacy_steps).any(too_deep) {
        return deep_failure();
    }
    let mut notes = Notes::default();
    let stored = steps_json.filter(|v| !v.is_null()).cloned();
    let original = || steps_json.cloned().unwrap_or_else(|| legacy_steps.into());
    let steps = match stored.map(|v| unpack_noted(v, "", &mut notes)) {
        Some(Value::Array(steps)) => steps,
        Some(blank) if is_blank(&blank) => Vec::new(),
        Some(_) => {
            notes.fail("", "not a list of steps");
            return notes.finish(Value::Null, original);
        }
        None => {
            if !legacy_steps.is_empty() {
                notes.changed("", "read from the old table of steps");
            }
            legacy_steps.to_vec()
        }
    };
    if steps.is_empty() {
        notes.unused("", "an action without steps matches every event");
    }
    let steps: Vec<_> = steps
        .into_iter()
        .enumerate()
        .map(|(i, step)| convert_step(step, &format!("[{i}]"), &mut notes))
        .collect();
    notes.finish(steps.into(), original)
}

fn convert_step(step: Value, path: &str, notes: &mut Notes) -> Value {
    let Value::Object(map) = step else {
        notes.block(path, "not a step");
        return step;
    };
    let mut f = Fields::new(map, path);
    let mut step = Map::new();
    // An empty text means that the field is not used (migration 0168).
    for key in ["event", "selector", "tag_name", "text", "href", "url"] {
        put(&mut step, key, f.text(notes, key));
    }
    for (key, of) in [
        ("text_matching", "text"),
        ("href_matching", "href"),
        ("url_matching", "url"),
    ] {
        let had = f.peek(key).is_some();
        let mut matching = f.word(notes, key, &["exact", "contains", "regex"]);
        if matching.is_none() && step.contains_key(of) {
            // `steps_to_expr`: anything else is `contains` for the URL and exact for the rest.
            let default = if of == "url" { "contains" } else { "exact" };
            if !had {
                notes.changed(&f.at(key), format!("missing, read as `{default}`"));
            }
            matching = Some(default.into());
        }
        put(&mut step, key, matching);
    }
    let raw = f.take("properties");
    let path = f.at("properties");
    if let Some(properties) = entity(raw, "event", &path, notes) {
        for (i, property) in properties.iter().enumerate() {
            check_supported(property, &format!("{path}[{i}]"), notes);
        }
        step.insert("properties".into(), properties.into());
    }
    f.finish(notes, COLUMNS);
    if step.is_empty() {
        notes.unused(
            f_path(&path),
            "a step without conditions matches every event",
        );
    }
    step.into()
}

/// The step a path like `[0].properties` is in.
fn f_path(path: &str) -> &str {
    path.split('.').next().unwrap_or_default()
}
