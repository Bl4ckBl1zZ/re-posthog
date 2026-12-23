//! CSS selectors as patterns for `elements_chain`, which has the clicked element first
//! and then its parents: `a.big.red:attr__href="/x"nth-child="1";div:nth-child="2"`.
//! Classes and attributes are sorted.

use std::fmt::Write as _;

/// Classes that the selector does not name.
const CLASSES: &str = r#"(?:\.[^.;"]*)*?"#;
/// Attributes that the selector does not name.
const ATTRIBUTES: &str = r#"(?:[^"=;]*="(?:[^"\\]|\\.)*")*?"#;
const ANY: &str = r#"[^:;"]*(?::[^:;"=]+)*(?::(?:[^"=;]*="(?:[^"\\]|\\.)*")*)?"#;

#[derive(Default)]
struct Part {
    tag: String,
    classes: Vec<String>,
    /// Key and a pattern for the value.
    attributes: Vec<(String, String)>,
    /// The next part is the parent itself, not one further out.
    is_child: bool,
}

/// Patterns of which one must match, or what is wrong with the selector.
pub(crate) fn patterns(selector: &str) -> Result<Vec<String>, String> {
    if selector.len() > 5_000 {
        return Err("The selector is too long.".into());
    }
    let mut reader = Reader {
        rest: selector.trim(),
    };
    let mut all = vec![];
    loop {
        let parts = reader.chain()?;
        all.push(pattern(parts));
        match reader.rest.strip_prefix(',') {
            Some(rest) => reader.rest = rest.trim_start(),
            None if reader.rest.is_empty() => return Ok(all),
            None => return Err(reader.unknown()),
        }
    }
}

fn pattern(parts: Vec<Part>) -> String {
    let mut out = String::from("(?:^|;)");
    // The selector has the outermost element first.
    for (index, mut part) in parts.into_iter().rev().enumerate() {
        if index > 0 {
            out.push(';');
            if !part.is_child {
                let _ = write!(out, "(?:{ANY};)*");
            }
        }
        match part.tag.as_str() {
            "" | "*" => out.push_str(r#"[^.:;"]*"#),
            tag => out.push_str(&escape(tag)),
        }
        part.classes.sort();
        part.classes.dedup();
        for class in &part.classes {
            let _ = write!(out, r"{CLASSES}\.{}", escape(class));
        }
        out.push_str(CLASSES);
        part.attributes.sort_by_key(|(key, _)| order(key));
        if part.attributes.is_empty() {
            let _ = write!(out, "(?::{ATTRIBUTES})?");
        } else {
            let _ = write!(out, ":{ATTRIBUTES}");
            for (key, value) in &part.attributes {
                let _ = write!(out, r#"{}="{value}"{ATTRIBUTES}"#, escape(key));
            }
        }
    }
    out.push_str("(?:;|$)");
    out
}

/// Attributes are sorted like this in the chain: punctuation, digits, letters.
fn order(key: &str) -> Vec<(u8, char)> {
    let weight = |c: char| match c {
        '_' => (0, c),
        '-' => (1, c),
        c if c.is_ascii_digit() => (3, c),
        c if c.is_alphabetic() => (4, c.to_ascii_lowercase()),
        c => (2, c),
    };
    key.chars().map(weight).collect()
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_punctuation() && c != '_' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// As it is in the chain, where quotes have a backslash.
fn value(text: &str) -> String {
    escape(&text.replace('"', "\\\""))
}

/// Any characters inside a value.
const SOME: &str = r#"(?:[^"\\]|\\.)*"#;

struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    fn unknown(&self) -> String {
        let shown: String = self.rest.chars().take(30).collect();
        format!("Cannot read the selector at `{shown}`.")
    }

    fn take(&mut self, c: char) -> bool {
        let found = self.rest.strip_prefix(c);
        self.rest = found.unwrap_or(self.rest);
        found.is_some()
    }

    fn name(&mut self) -> Result<String, String> {
        let mut out = String::new();
        let mut chars = self.rest.char_indices();
        let mut end = self.rest.len();
        while let Some((at, c)) = chars.next() {
            match c {
                '\\' => out.extend(chars.next().map(|(_, c)| c)),
                c if c.is_alphanumeric() || c == '-' || c == '_' => out.push(c),
                _ => {
                    end = at;
                    break;
                }
            }
        }
        if out.is_empty() {
            return Err(self.unknown());
        }
        self.rest = &self.rest[end..];
        Ok(out)
    }

    fn chain(&mut self) -> Result<Vec<Part>, String> {
        let mut parts = vec![self.part()?];
        loop {
            let trimmed = self.rest.trim_start();
            let is_apart = trimmed.len() < self.rest.len();
            self.rest = trimmed;
            if self.rest.is_empty() || self.rest.starts_with(',') {
                return Ok(parts);
            }
            if self.take('>') {
                self.rest = self.rest.trim_start();
                if let Some(parent) = parts.last_mut() {
                    parent.is_child = true;
                }
            } else if !is_apart {
                return Err(self.unknown());
            }
            parts.push(self.part()?);
        }
    }

    fn part(&mut self) -> Result<Part, String> {
        let mut part = Part::default();
        let start = self.rest.len();
        if self.take('*') {
            part.tag.push('*');
        } else if self
            .rest
            .starts_with(|c: char| c.is_alphanumeric() || c == '\\')
        {
            part.tag = self.name()?;
        }
        loop {
            if self.take('.') {
                part.classes.push(self.name()?);
            } else if self.take('#') {
                let id = value(&self.name()?);
                part.attributes.push(("attr_id".into(), id));
            } else if self.take('[') {
                part.attributes.push(self.attribute()?);
            } else if self.rest.starts_with(':') {
                part.attributes.push(self.position()?);
            } else if self.rest.len() == start {
                return Err(self.unknown());
            } else {
                return Ok(part);
            }
        }
    }

    fn position(&mut self) -> Result<(String, String), String> {
        for name in ["nth-child", "nth-of-type"] {
            let inner = self.rest[1..]
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('('))
                .and_then(|rest| rest.split_once(')'));
            if let Some((number, rest)) = inner {
                let number: u32 = number.trim().parse().map_err(|_| self.unknown())?;
                self.rest = rest;
                return Ok((name.into(), number.to_string()));
            }
        }
        Err(self.unknown())
    }

    fn attribute(&mut self) -> Result<(String, String), String> {
        self.rest = self.rest.trim_start();
        let name = self.name()?;
        let key = match name.as_str() {
            "id" => "attr_id".to_owned(),
            "nth-child" | "nth-of-type" | "text" | "href" => name,
            _ => format!("attr__{name}"),
        };
        self.rest = self.rest.trim_start();
        if self.take(']') {
            return Ok((key, SOME.into()));
        }
        let kind = ['^', '$', '*', '~'].into_iter().find(|c| self.take(*c));
        if !self.take('=') {
            return Err(self.unknown());
        }
        self.rest = self.rest.trim_start();
        let quote = self.rest.chars().next().filter(|c| matches!(c, '"' | '\''));
        let text = match quote {
            None => self.name()?,
            Some(quote) => {
                let mut text = String::new();
                let mut chars = self.rest.char_indices().skip(1);
                loop {
                    match chars.next() {
                        None => return Err(self.unknown()),
                        Some((_, '\\')) => text.extend(chars.next().map(|(_, c)| c)),
                        Some((at, c)) if c == quote => {
                            self.rest = &self.rest[at + 1..];
                            break;
                        }
                        Some((_, c)) => text.push(c),
                    }
                }
                text
            }
        };
        self.rest = self.rest.trim_start();
        if !self.take(']') {
            return Err(self.unknown());
        }
        let text = value(&text);
        let pattern = match kind {
            None => text,
            Some('^') => format!("{text}{SOME}"),
            Some('$') => format!("{SOME}{text}"),
            Some('*') => format!("{SOME}{text}{SOME}"),
            Some(_) => format!(r#"(?:{SOME}\s)?{text}(?:\s{SOME})?"#),
        };
        Ok((key, pattern))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_elements() {
        let chain = r#"a.big.md:flex.red:attr__data-x="one \" two; b.c:"attr__href="/go"attr_id="buy"href="/go"nth-child="2"nth-of-type="1"text="Buy";span:nth-child="1";div.card:attr__role="main"nth-child="3"nth-of-type="1";body"#;
        for (selector, expected) in [
            ("a", true),
            ("b", false),
            ("*", true),
            ("span", true),
            (".big", true),
            (".bi", false),
            (".red.big", true),
            ("a.big.blue", false),
            (r".md\:flex", true),
            (".c", false),
            ("#buy", true),
            ("a#buy.red[href='/go']", true),
            ("[data-x]", true),
            ("[data-y]", false),
            ("[data-x^=one]", true),
            ("[href$=\"o\"]", true),
            ("[href*=\"x\"]", false),
            ("[data-x~='two;']", true),
            (r#"[data-x="one \" two; b.c:"]"#, true),
            ("a:nth-child(2)", true),
            ("a:nth-child(3)", false),
            ("span > a", true),
            ("div > a", false),
            ("div a", true),
            ("div.card > span > a.red:nth-child(2)", true),
            ("a div", false),
            ("body [role=main] a", true),
            ("p, a", true),
            ("p, b", false),
            (".card .big", true),
            (".big .card", false),
        ] {
            let patterns = patterns(selector).unwrap();
            let found = patterns.iter().any(|pattern| {
                let regex = fancy_regex::Regex::new(pattern).unwrap();
                regex.is_match(chain).unwrap()
            });
            assert_eq!(found, expected, "{selector}: {patterns:?}");
        }
        for wrong in [
            "",
            "a >",
            "a:hover",
            "[x",
            "a[x='1]",
            "a!b",
            ":nth-child(2n)",
            ".",
            "a,",
        ] {
            assert!(patterns(wrong).is_err(), "{wrong}");
        }
    }
}
