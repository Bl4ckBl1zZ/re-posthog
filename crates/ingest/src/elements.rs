//! The text form of the clicked element and its parents, `elements_chain`.

use std::cmp::Ordering;

use crate::json::{Object, is_truthy, js_string};

/// Takes `$elements_chain`, or builds it from `$elements`, which old clients send.
pub fn take_chain(properties: &mut Object<'_>) -> String {
    let chain = properties.get("$elements_chain");
    let chain = if is_truthy(chain) {
        js_string(chain.unwrap_or_default())
    } else {
        properties
            .get("$elements")
            .map(from_elements)
            .unwrap_or_default()
    };
    properties.remove("$elements_chain");
    properties.remove("$elements");
    chain
}

fn from_elements(raw: &str) -> String {
    let elements: Vec<&serde_json::value::RawValue> = serde_json::from_str(raw).unwrap_or_default();
    let elements = elements
        .iter()
        .filter_map(|raw| Object::parse(raw.get()).ok());
    elements.map(|e| element(&e)).collect::<Vec<_>>().join(";")
}

fn element(element: &Object<'_>) -> String {
    let text = |key: &str| {
        element
            .get(key)
            .filter(|raw| is_truthy(Some(raw)))
            .map(js_string)
    };
    let mut out = text("tag_name").unwrap_or_default();
    if let Some(class) = element
        .get("attr__class")
        .filter(|raw| is_truthy(Some(raw)))
    {
        let mut classes: Vec<String> = serde_json::from_str(class)
            .unwrap_or_else(|_| js_string(class).split(' ').map(str::to_owned).collect());
        classes.sort();
        for class in classes {
            out.push('.');
            out.push_str(&class.replace('"', ""));
        }
    }
    let number = |key: &str| {
        let raw = element.get(key).filter(|raw| *raw != "null");
        raw.map_or("0".into(), js_string)
    };
    let mut attributes = vec![
        ("nth-child".to_owned(), number("nth_child")),
        ("nth-of-type".to_owned(), number("nth_of_type")),
    ];
    let own = [
        ("text", text("$el_text").map(|text| cut(&text, 400).into())),
        (
            "href",
            text("attr__href").map(|href| cut(&href, 2048).into()),
        ),
        ("attr_id", text("attr__id")),
    ];
    for (key, value) in own {
        attributes.extend(value.map(|value| (key.to_owned(), value)));
    }
    for (key, raw) in element.iter() {
        if key.starts_with("attr__") && raw != "null" {
            attributes.push((key.into(), js_string(raw)));
        }
    }
    attributes.sort_by(|(a, _), (b, _)| compare(a, b));
    out.push(':');
    for (key, value) in attributes {
        let escape = |text: String| text.replace('"', "\\\"");
        out.push_str(&format!("{}=\"{}\"", escape(key), escape(value)));
    }
    out
}

/// The first `units` UTF-16 units. A pair that would be split is left out.
pub fn cut(text: &str, units: usize) -> &str {
    // Text never has more units than bytes.
    if text.len() <= units {
        return text;
    }
    let mut used = 0;
    let end = text.char_indices().find(|(_, character)| {
        used += character.len_utf16();
        used > units
    });
    end.map_or(text, |(end, _)| &text[..end])
}

/// The order of `localeCompare` for the characters that attribute names have:
/// punctuation, digits, letters, and small letters before large ones.
fn compare(a: &str, b: &str) -> Ordering {
    const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    let weight = |character: char| match PUNCTUATION.find(character) {
        Some(at) => (0, at as u32),
        None if character.is_ascii_digit() => (1, character as u32),
        None => (2, character.to_ascii_lowercase() as u32),
    };
    let weights = a.chars().map(weight).cmp(b.chars().map(weight));
    let case = |text: &str| {
        text.chars()
            .map(|c| c.is_ascii_uppercase())
            .collect::<Vec<_>>()
    };
    weights.then_with(|| case(a).cmp(&case(b)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(json: &str) -> (String, String) {
        let mut properties = Object::parse(json).unwrap();
        let chain = take_chain(&mut properties);
        (chain, properties.to_json())
    }

    #[test]
    fn the_ready_chain_wins() {
        let json = r#"{"$elements_chain":"a:href=\"/x\"","$elements":[{"tag_name":"p"}],"k":1}"#;
        assert_eq!(chain(json), ("a:href=\"/x\"".into(), r#"{"k":1}"#.into()));
        assert_eq!(chain(r#"{"k":1}"#), (String::new(), r#"{"k":1}"#.into()));
        assert_eq!(chain(r#"{"$elements":[]}"#), (String::new(), "{}".into()));
        assert_eq!(chain(r#"{"$elements":"x"}"#), (String::new(), "{}".into()));
    }

    /// The cases of PostHog's `elements-chain.test.ts`, with its results.
    #[test]
    fn builds_the_chain_as_posthog_does() {
        for (element, expected) in [
            (
                r#"{"tag_name":"a","attr__href":"/go","attr__class":"small","$el_text":"hello you",
                    "attr__prop":"value","attr__data-attr":"one \" two; three","nth_child":1,"nth_of_type":0}"#,
                r#"a.small:attr__class="small"attr__data-attr="one \" two; three"attr__href="/go"attr__prop="value"href="/go"nth-child="1"nth-of-type="0"text="hello you""#,
            ),
            (
                r#"{"tag_name":"div","attr__id":"nested"}"#,
                r#"div:attr__id="nested"attr_id="nested"nth-child="0"nth-of-type="0""#,
            ),
            (
                r#"{"attr__class":["wide","blue\"","x:y"]}"#,
                r#".blue.wide.x:y:attr__class="wide,blue\",x:y"nth-child="0"nth-of-type="0""#,
            ),
            (
                r#"{"tag_name":"div","$el_text":"","attr__empty":""}"#,
                r#"div:attr__empty=""nth-child="0"nth-of-type="0""#,
            ),
        ] {
            let (built, _) = chain(&format!(r#"{{"$elements":[{element}]}}"#));
            assert_eq!(built, expected);
        }
        let two = r#"{"$elements":[{"tag_name":"a","nth_child":1},{"tag_name":"p"}]}"#;
        let expected = r#"a:nth-child="1"nth-of-type="0";p:nth-child="0"nth-of-type="0""#;
        assert_eq!(chain(two).0, expected);
    }

    #[test]
    fn cuts_at_utf_16_units() {
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(cut("abcd", 3), "abc");
        assert_eq!(cut("éé", 2), "éé");
        assert_eq!(cut("🦔🦔", 3), "🦔");
        assert_eq!(cut(&"🦔".repeat(150), 200), "🦔".repeat(100));
    }
}
