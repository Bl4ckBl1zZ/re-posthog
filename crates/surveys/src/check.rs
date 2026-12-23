//! Checks the parts of a survey that SDKs read, and cleans the HTML in them.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use app_core::error::ApiError;
use app_flags::surveys::{TEXTS, is_language, language};
use serde_json::{Map, Value};
use uuid::Uuid;

type Object = Map<String, Value>;

const QUESTION_TEXTS: [&str; 5] = [
    "question",
    "description",
    "buttonText",
    "lowerBoundLabel",
    "upperBoundLabel",
];
const MATCH_TYPES: [&str; 6] = [
    "regex",
    "not_regex",
    "exact",
    "is_not",
    "icontains",
    "not_icontains",
];
const POSITIONS: [&str; 11] = [
    "top_left",
    "top_center",
    "top_right",
    "middle_left",
    "middle_center",
    "middle_right",
    "left",
    "center",
    "right",
    "next_to_trigger",
    "bottom-right",
];
const MAX_QUESTIONS: usize = 100;
const MAX_BYTES: usize = 512 * 1024;

fn fail<T>(attr: &str, detail: impl Into<String>) -> Result<T, ApiError> {
    Err(ApiError::invalid(attr, detail))
}

/// HTML without scripts. Other text stays as it is.
fn clean(text: &str) -> String {
    static CLEANER: LazyLock<ammonia::Builder<'static>> = LazyLock::new(|| {
        let mut cleaner = ammonia::Builder::default();
        cleaner
            .link_rel(Some("noopener"))
            .add_generic_attributes(["style", "lang", "title", "width", "height"])
            .add_tag_attributes("a", ["target"]);
        cleaner
    });
    match ammonia::is_html(text) {
        true => CLEANER.clean(text).to_string(),
        false => text.to_owned(),
    }
}

fn object(value: Value, attr: &str) -> Result<Object, ApiError> {
    let size = serde_json::to_vec(&value).map_or(usize::MAX, |text| text.len());
    match value {
        Value::Object(object) if size <= MAX_BYTES => Ok(object),
        Value::Object(_) => fail(attr, "This is too long."),
        _ => fail(attr, "An object is needed."),
    }
}

/// Cleans the given texts. Null is the same as absent.
fn texts(object: &mut Object, names: &[&str], attr: &str) -> Result<(), ApiError> {
    for name in names {
        match object.get_mut(*name) {
            None | Some(Value::Null) => {}
            Some(Value::String(text)) => *text = clean(text),
            Some(_) => return fail(attr, format!("`{name}` must be a text.")),
        }
    }
    Ok(())
}

fn one_of(object: &Object, name: &str, choices: &[&str], attr: &str) -> Result<(), ApiError> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(text)) if choices.contains(&text.as_str()) => Ok(()),
        Some(_) => fail(
            attr,
            format!("`{name}` must be one of {}.", choices.join(", ")),
        ),
    }
}

fn boolean(object: &Object, name: &str, attr: &str) -> Result<(), ApiError> {
    match object.get(name) {
        None | Some(Value::Null | Value::Bool(_)) => Ok(()),
        Some(_) => fail(attr, format!("`{name}` must be true or false.")),
    }
}

/// `https`, or a mail address.
fn link(object: &Object, attr: &str) -> Result<(), ApiError> {
    let link = match object.get("link") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::String(link)) if link.is_empty() => return Ok(()),
        Some(Value::String(link)) => link,
        Some(_) => return fail(attr, "`link` must be a text."),
    };
    let safe = !link.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\"".contains(c));
    let known = match link.split_once(':') {
        Some(("https", rest)) => rest
            .strip_prefix("//")
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with(['/', '?', '#'])),
        Some(("mailto", address)) => address
            .split_once('@')
            .is_some_and(|(name, host)| !name.is_empty() && host.contains('.')),
        _ => false,
    };
    match safe && known {
        true => Ok(()),
        false => fail(attr, "The link must start with https:// or mailto:."),
    }
}

fn choices(value: &mut Value, attr: &str) -> Result<usize, ApiError> {
    let Value::Array(choices) = value else {
        return fail(attr, "`choices` must be a list of texts.");
    };
    for choice in choices.iter_mut() {
        match choice {
            Value::String(text) if !text.trim().is_empty() => *text = clean(text),
            _ => return fail(attr, "Choices must be texts, and not empty."),
        }
    }
    Ok(choices.len())
}

pub fn base_language(code: &str) -> Result<String, ApiError> {
    let code = match code.trim() {
        "" => "en".to_owned(),
        code => language(code),
    };
    match is_language(&code) {
        true => Ok(code),
        false => fail(
            "base_language",
            format!("\"{code}\" is not a language code, such as en or es-MX."),
        ),
    }
}

/// Calls `check` for each language, and gives all in the form that SDKs look for. A
/// survey keeps the languages it has, even if no browser could have them.
fn translations(
    value: Value,
    base: &str,
    stored: Option<&Value>,
    attr: &str,
    mut check: impl FnMut(&mut Object) -> Result<(), ApiError>,
) -> Result<Value, ApiError> {
    let mut result = Object::new();
    for (code, translation) in object(value, attr)? {
        let mut translation = object(translation, attr)?;
        check(&mut translation)?;
        if translation.is_empty() {
            continue;
        }
        let known = stored.is_some_and(|stored| stored.get(&code).is_some());
        let normal = language(&code);
        if !known && !is_language(&normal) {
            return fail(
                attr,
                format!("\"{code}\" is not a language code, such as es or es-MX."),
            );
        }
        if !known && normal == base {
            let detail = format!("\"{code}\" is the language of the survey itself.");
            return fail(attr, detail);
        }
        if result.keys().any(|other| language(other) == normal) {
            return fail(
                attr,
                format!("There are two translations for \"{normal}\"."),
            );
        }
        result.insert(if known { code } else { normal }, translation.into());
    }
    Ok(result.into())
}

pub fn survey_translations(
    value: Value,
    base: &str,
    stored: Option<&Value>,
) -> Result<Value, ApiError> {
    let attr = "translations";
    translations(value, base, stored, attr, |translation| {
        translation.retain(|name, _| {
            name == "name" || name == "description" || TEXTS.contains(&name.as_str())
        });
        texts(translation, &["name", "description"], attr)?;
        texts(translation, &TEXTS, attr)
    })
}

/// `stored` are the questions it has now.
pub fn questions(value: Value, base: &str, stored: &[Value]) -> Result<Value, ApiError> {
    let attr = "questions";
    let Value::Array(questions) = value else {
        return fail(attr, "Questions must be a list.");
    };
    if questions.len() > MAX_QUESTIONS {
        return fail(
            attr,
            format!("A survey has at most {MAX_QUESTIONS} questions."),
        );
    }
    let count = questions.len();
    let mut result = Vec::with_capacity(count);
    for (index, value) in questions.into_iter().enumerate() {
        // What was copied from PostHog can be saved again.
        if stored.contains(&value) && value["branching"].is_null() {
            result.push(value);
            continue;
        }
        let old = stored.get(index).map(|question| &question["translations"]);
        let question =
            question(object(value, attr)?, base, old, count).map_err(|error| match error {
                ApiError::Invalid { detail, .. } => {
                    ApiError::invalid(attr, format!("Question {}: {detail}", index + 1))
                }
                other => other,
            })?;
        result.push(question.into());
    }
    give_ids(&mut result, stored)?;
    Ok(result.into())
}

fn question(
    mut question: Object,
    base: &str,
    stored: Option<&Value>,
    count: usize,
) -> Result<Object, ApiError> {
    let attr = "questions";
    if question
        .get("question")
        .and_then(Value::as_str)
        .is_none_or(|text| text.trim().is_empty())
    {
        return fail(attr, "The text of the question is needed.");
    }
    texts(&mut question, &QUESTION_TEXTS, attr)?;
    one_of(&question, "descriptionContentType", &["text", "html"], attr)?;
    for name in [
        "optional",
        "shuffleOptions",
        "hasOpenChoice",
        "skipSubmitButton",
        "isNpsQuestion",
        "hideButton",
    ] {
        boolean(&question, name, attr)?;
    }
    let kinds = ["open", "link", "rating", "single_choice", "multiple_choice"];
    let kind = question
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let kind = match kinds.iter().find(|known| **known == kind) {
        Some(kind) => *kind,
        None => return fail(attr, format!("`type` must be one of {}.", kinds.join(", "))),
    };
    let mut choice_count = None;
    match kind {
        "rating" => {
            one_of(&question, "display", &["number", "emoji"], attr)?;
            let scale = question.get("scale").and_then(Value::as_i64);
            if !matches!(scale, Some(2 | 3 | 5 | 7 | 10)) {
                return fail(attr, "`scale` must be 2, 3, 5, 7 or 10.");
            }
        }
        "single_choice" | "multiple_choice" => {
            let found = choices(question.entry("choices").or_insert(Value::Null), attr)?;
            if found == 0 {
                return fail(attr, "At least one choice is needed.");
            }
            choice_count = Some(found);
        }
        "link" => link(&question, attr)?,
        _ => validation(question.get("validation"))?,
    }
    branching(question.get("branching"), kind, count)?;
    if let Some(value) = question
        .remove("translations")
        .filter(|value| !value.is_null())
    {
        let translated = translations(value, base, stored, attr, |translation| {
            translation.retain(|name, _| {
                name == "choices" || name == "link" || QUESTION_TEXTS.contains(&name.as_str())
            });
            texts(translation, &QUESTION_TEXTS, attr)?;
            link(translation, attr)?;
            match (translation.get_mut("choices"), choice_count) {
                (Some(translated), Some(count)) => {
                    if choices(translated, attr)? != count {
                        let detail = "A translation needs as many choices as the question has.";
                        return fail(attr, detail);
                    }
                }
                (Some(_), None) => drop(translation.remove("choices")),
                (None, _) => {}
            }
            Ok(())
        })?;
        question.insert("translations".into(), translated);
    }
    Ok(question)
}

/// Rules for the length of an open answer.
fn validation(rules: Option<&Value>) -> Result<(), ApiError> {
    let attr = "questions";
    let rules = match rules {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Array(rules)) => rules,
        Some(_) => return fail(attr, "`validation` must be a list."),
    };
    let mut limits = HashMap::new();
    for rule in rules {
        let kind = rule["type"].as_str().unwrap_or_default();
        match (kind, &rule["value"]) {
            ("email", _) | ("min_length" | "max_length", Value::Null) => {}
            ("min_length" | "max_length", value) => match value.as_u64().filter(|value| *value > 0)
            {
                Some(value) => drop(limits.insert(kind, value)),
                None => return fail(attr, "A length must be a whole number above 0."),
            },
            _ => return fail(attr, "A rule must be min_length, max_length or email."),
        }
    }
    match (limits.get("min_length"), limits.get("max_length")) {
        (Some(min), Some(max)) if min > max => {
            fail(attr, "The shortest length is above the longest one.")
        }
        _ => Ok(()),
    }
}

/// posthog-js breaks on an index that does not exist.
fn branching(branching: Option<&Value>, kind: &str, count: usize) -> Result<(), ApiError> {
    let attr = "questions";
    let Some(branching) = branching.filter(|branching| !branching.is_null()) else {
        return Ok(());
    };
    let exists = |index: &Value| index.as_u64().is_some_and(|index| index < count as u64);
    let unknown = "It branches to a question that does not exist.";
    match branching["type"].as_str().unwrap_or_default() {
        "next_question" | "end" => Ok(()),
        "specific_question" if exists(&branching["index"]) => Ok(()),
        "specific_question" => fail(attr, unknown),
        "response_based" if !matches!(kind, "rating" | "single_choice") => fail(
            attr,
            "Only ratings and single choices can branch by the answer.",
        ),
        "response_based" => {
            let Some(targets) = branching["responseValues"].as_object() else {
                return fail(attr, "`responseValues` must be an object.");
            };
            let known = |target: &Value| {
                exists(target) || matches!(target.as_str(), Some("end" | "next_question"))
            };
            match targets.values().all(known) {
                true => Ok(()),
                false => fail(attr, unknown),
            }
        }
        _ => fail(attr, "Unknown kind of branching."),
    }
}

/// Answers are stored by the id of the question. One that comes without its id gets it
/// back if it is clear which question it was.
fn give_ids(questions: &mut [Value], stored: &[Value]) -> Result<(), ApiError> {
    let same = |a: &Value, b: &Value| a["type"] == b["type"] && a["question"] == b["question"];
    let has_id = |question: &Value| question["id"].as_str().is_some_and(|id| !id.is_empty());
    let mut used: HashSet<String> = HashSet::new();
    for question in questions.iter().filter(|question| has_id(question)) {
        if !used.insert(question["id"].as_str().unwrap_or_default().to_owned()) {
            return fail("questions", "Two questions have the same id.");
        }
    }
    let new: Vec<Value> = questions.iter().filter(|q| !has_id(q)).cloned().collect();
    for question in questions.iter_mut().filter(|question| !has_id(question)) {
        let mut old = stored.iter().filter(|old| {
            old["id"].as_str().is_some_and(|id| !used.contains(id)) && same(old, question)
        });
        let id = match (old.next(), old.next()) {
            (Some(old), None) if new.iter().filter(|new| same(new, question)).count() == 1 => {
                old["id"].clone()
            }
            _ => Uuid::new_v4().to_string().into(),
        };
        question["id"] = id;
    }
    Ok(())
}

pub fn appearance(value: Value) -> Result<Value, ApiError> {
    let attr = "appearance";
    let mut appearance = object(value, attr)?;
    texts(&mut appearance, &TEXTS, attr)?;
    texts(&mut appearance, &["placeholder", "widgetLabel"], attr)?;
    let html = ["text", "html"];
    one_of(
        &appearance,
        "thankYouMessageDescriptionContentType",
        &html,
        attr,
    )?;
    one_of(
        &appearance,
        "introScreenDescriptionContentType",
        &html,
        attr,
    )?;
    one_of(&appearance, "position", &POSITIONS, attr)?;
    one_of(
        &appearance,
        "tabPosition",
        &["top", "left", "right", "bottom"],
        attr,
    )?;
    one_of(
        &appearance,
        "widgetType",
        &["button", "tab", "selector"],
        attr,
    )?;
    for name in [
        "whiteLabel",
        "autoDisappear",
        "displayThankYouMessage",
        "displayIntroScreen",
        "shuffleQuestions",
        "allowGoBack",
    ] {
        boolean(&appearance, name, attr)?;
    }
    match appearance.get("surveyPopupDelaySeconds") {
        None | Some(Value::Null) => {}
        Some(delay) if delay.as_f64().is_some_and(|delay| delay >= 0.0) => {}
        Some(_) => return fail(attr, "The delay must be a number of seconds."),
    }
    Ok(app_flags::surveys::appearance(appearance.into()))
}

/// Gives the conditions as they are stored, with only the ids of the actions.
pub fn conditions(value: Value) -> Result<Value, ApiError> {
    let attr = "conditions";
    let mut conditions = object(value, attr)?;
    match conditions.get("seenSurveyWaitPeriodInDays") {
        None | Some(Value::Null) => {}
        Some(days)
            if days
                .as_f64()
                .is_some_and(|days| (0.0..=3650.0).contains(&days)) => {}
        Some(_) => return fail(attr, "The wait period must be a number of days."),
    }
    for name in ["url", "selector", "linkedFlagVariant"] {
        if conditions
            .get(name)
            .is_some_and(|value| !value.is_null() && !value.is_string())
        {
            return fail(attr, format!("`{name}` must be a text."));
        }
    }
    one_of(&conditions, "urlMatchType", &MATCH_TYPES, attr)?;
    one_of(&conditions, "deviceTypesMatchType", &MATCH_TYPES, attr)?;
    match conditions.get("deviceTypes") {
        None | Some(Value::Null) => {}
        Some(Value::Array(types))
            if types
                .iter()
                .all(|kind| matches!(kind.as_str(), Some("Desktop" | "Mobile" | "Tablet"))) => {}
        Some(_) => return fail(attr, "Device types are Desktop, Mobile and Tablet."),
    }
    for name in ["events", "cancelEvents", "actions"] {
        let Some(group) = conditions.get_mut(name).filter(|group| !group.is_null()) else {
            continue;
        };
        let Some(group) = group.as_object_mut() else {
            return fail(attr, format!("`{name}` must be an object."));
        };
        if name == "events" {
            boolean(group, "repeatedActivation", attr)?;
        }
        let values = match group
            .entry("values")
            .or_insert_with(|| Value::Array(vec![]))
        {
            Value::Array(values) => values,
            _ => return fail(attr, format!("`{name}.values` must be a list.")),
        };
        for value in values {
            if name != "actions" {
                if value["name"].as_str().is_none_or(str::is_empty) {
                    return fail(attr, "Each event needs a name.");
                }
                continue;
            }
            let id = value["id"]
                .as_i64()
                .or_else(|| value["id"].as_str()?.parse().ok());
            match id.filter(|id| *id > 0) {
                Some(id) => *value = serde_json::json!({"id": id}),
                None => return fail(attr, "Each action needs an id."),
            }
        }
    }
    Ok(conditions.into())
}

pub fn action_ids(conditions: Option<&Value>) -> Vec<i64> {
    let actions = conditions.and_then(|conditions| conditions.pointer("/actions/values"));
    let actions = actions.and_then(Value::as_array).into_iter().flatten();
    actions.filter_map(|action| action["id"].as_i64()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn problem(question: Value) -> String {
        let result = questions(json!([question]), "en", &[]);
        result.map_or_else(|error| error.to_string(), |fine| panic!("accepted {fine}"))
    }

    #[test]
    fn html_without_scripts() {
        let question = json!({"type": "open", "question": "<b>Hi</b><script>x()</script>",
            "description": "1 < 2 & 3", "id": "q"});
        let clean = questions(json!([question]), "en", &[]).unwrap();
        assert_eq!(clean[0]["question"], "<b>Hi</b>");
        assert_eq!(clean[0]["description"], "1 < 2 & 3");
        let html = "<a href=\"javascript:x()\" onclick=\"y()\">z</a>";
        let appearance = appearance(json!({"thankYouMessageHeader": html})).unwrap();
        assert_eq!(
            appearance["thankYouMessageHeader"],
            "<a rel=\"noopener\">z</a>"
        );
    }

    #[test]
    fn bad_questions() {
        for (question, expected) in [
            (
                json!({"type": "open", "question": " "}),
                "text of the question",
            ),
            (json!({"type": "stars", "question": "a"}), "`type`"),
            (
                json!({"type": "rating", "question": "a", "scale": 4}),
                "`scale`",
            ),
            (
                json!({"type": "single_choice", "question": "a", "choices": []}),
                "one choice",
            ),
            (
                json!({"type": "single_choice", "question": "a", "choices": [""]}),
                "not empty",
            ),
            (
                json!({"type": "link", "question": "a", "link": "javascript:x"}),
                "https",
            ),
            (
                json!({"type": "link", "question": "a", "link": "http://a.com"}),
                "https",
            ),
            (
                json!({"type": "open", "question": "a", "branching":
                {"type": "specific_question", "index": 1}}),
                "does not exist",
            ),
            (
                json!({"type": "open", "question": "a", "branching":
                {"type": "response_based", "responseValues": {}}}),
                "Only ratings",
            ),
            (
                json!({"type": "open", "question": "a", "validation":
                [{"type": "min_length", "value": 9}, {"type": "max_length", "value": 3}]}),
                "shortest",
            ),
            (
                json!({"type": "single_choice", "question": "a", "choices": ["x", "y"],
                "translations": {"es": {"choices": ["x"]}}}),
                "as many choices",
            ),
            (
                json!({"type": "open", "question": "a", "translations": {"en": {"question": "b"}}}),
                "survey itself",
            ),
            (
                json!({"type": "open", "question": "a", "translations": {"english": {"question": "b"}}}),
                "language code",
            ),
        ] {
            let problem = problem(question.clone());
            assert!(problem.contains(expected), "{question}: {problem}");
        }
    }

    #[test]
    fn questions_keep_their_ids() {
        let stored = [
            json!({"id": "a", "type": "open", "question": "One"}),
            json!({"id": "b", "type": "open", "question": "Two"}),
        ];
        let sent =
            json!([{"type": "open", "question": "Two"}, {"type": "open", "question": "New"}]);
        let result = questions(sent, "en", &stored).unwrap();
        assert_eq!(result[0]["id"], "b");
        assert!(Uuid::parse_str(result[1]["id"].as_str().unwrap()).is_ok());
    }
}
