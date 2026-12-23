//! PostHog's template language for inputs, as a subset: text with expressions in curly
//! brackets, such as `Hello {person.properties.name ?? 'you'}`. `docs/destinations.md`
//! lists what works.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, Utc};
use serde_json::{Map, Number, Value};
use sha2::{Digest as _, Sha256};

/// What an expression can start with.
const ROOTS: [&str; 6] = ["event", "person", "groups", "project", "source", "inputs"];
const MAX_DEPTH: usize = 40;
/// Of one rendered text.
const MAX_OUTPUT: usize = 1 << 20;
/// Of a list or an object, and of all inputs together. A short input can name a whole event
/// thousands of times.
const MAX_VALUE: usize = 8 << 20;
/// Memory for what `jsonParse` reads. The text can come from an event, and small values take
/// many times its length.
const MAX_PARSED: usize = 32 << 20;

/// With the arguments it takes.
const FUNCTIONS: &[(&str, usize, usize)] = &[
    ("arrayStringConcat", 1, 2),
    ("base64Decode", 1, 1),
    ("base64Encode", 1, 1),
    ("coalesce", 1, 20),
    ("concat", 1, 50),
    ("empty", 1, 1),
    ("encodeURLComponent", 1, 1),
    ("formatDateTime", 2, 3),
    ("has", 2, 2),
    ("if", 3, 3),
    ("ifNull", 2, 2),
    ("jsonParse", 1, 1),
    ("jsonStringify", 1, 2),
    ("keys", 1, 1),
    ("length", 1, 1),
    ("lower", 1, 1),
    ("not", 1, 1),
    ("notEmpty", 1, 1),
    ("now", 0, 0),
    ("replaceAll", 3, 3),
    ("replaceOne", 3, 3),
    ("round", 1, 2),
    ("sha256Hex", 1, 1),
    ("splitByString", 2, 2),
    ("substring", 2, 3),
    ("toFloat", 1, 1),
    ("toInt", 1, 1),
    ("toString", 1, 1),
    ("toUnixTimestamp", 1, 1),
    ("trim", 1, 1),
    ("upper", 1, 1),
    ("values", 1, 1),
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct TemplateError(pub String);

fn wrong<T>(message: impl Into<String>) -> Result<T, TemplateError> {
    Err(TemplateError(message.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Or,
    And,
    Coalesce,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    In,
    NotIn,
    Like(bool),
    NotLike(bool),
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Literal(Value),
    Root(String),
    Field(Box<Expr>, Box<Expr>),
    Array(Vec<Expr>),
    Object(Vec<(Expr, Expr)>),
    Not(Box<Expr>),
    Negative(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Choice(Box<[Expr; 3]>),
    Call(&'static str, Vec<Expr>),
    /// `f'...'`
    Text(Template),
}

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Text(String),
    Value(Expr),
}

/// Text with expressions.
#[derive(Debug, Clone, PartialEq)]
pub struct Template(Vec<Part>);

/// Makes values safe for the text they are put into.
pub type Escape = fn(&str) -> String;

impl Template {
    pub fn parse(text: &str) -> Result<Self, TemplateError> {
        let mut parser = Parser::new(text);
        let template = parser.template(None, 0)?;
        Ok(template)
    }

    /// Whether an expression starts with this name.
    pub fn uses(&self, root: &str) -> bool {
        self.0.iter().any(|part| match part {
            Part::Text(_) => false,
            Part::Value(expr) => expr.uses(root),
        })
    }

    /// Keeps the type of the value if the text is a single expression.
    pub fn render(&self, globals: &Value, escape: Option<Escape>) -> Result<Value, TemplateError> {
        if let [Part::Value(expr)] = self.0.as_slice() {
            let value = expr.eval(globals)?;
            return Ok(match (value, escape) {
                (Value::String(text), Some(escape)) => escape(&text).into(),
                (value, _) => value,
            });
        }
        let mut out = String::new();
        for part in &self.0 {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Value(expr) => {
                    let text = text(&expr.eval(globals)?);
                    match escape {
                        Some(escape) => out.push_str(&escape(&text)),
                        None => out.push_str(&text),
                    }
                }
            }
            check_size(out.len())?;
        }
        Ok(out.into())
    }
}

/// Checks every text in an input, also in lists and objects.
pub fn check(value: &Value) -> Result<(), TemplateError> {
    visit(value, &mut |text| Template::parse(text).map(|_| ()))
}

pub fn uses(value: &Value, root: &str) -> bool {
    let mut found = false;
    let _ = visit(value, &mut |text| {
        found |= Template::parse(text).is_ok_and(|template| template.uses(root));
        Ok(())
    });
    found
}

fn visit(
    value: &Value,
    with: &mut dyn FnMut(&str) -> Result<(), TemplateError>,
) -> Result<(), TemplateError> {
    match value {
        Value::String(text) => with(text),
        Value::Array(items) => items.iter().try_for_each(|item| visit(item, with)),
        Value::Object(items) => items.iter().try_for_each(|(key, item)| {
            with(key)?;
            visit(item, with)
        }),
        _ => Ok(()),
    }
}

/// Renders every text in an input.
pub fn render(
    value: &Value,
    globals: &Value,
    escape: Option<Escape>,
) -> Result<Value, TemplateError> {
    Ok(match value {
        Value::String(text) => Template::parse(text)?.render(globals, escape)?,
        Value::Array(items) => {
            let items = items.iter().map(|item| render(item, globals, escape));
            Value::Array(within(items, size)?)
        }
        Value::Object(items) => {
            let items = items.iter().map(|(key, item)| {
                let key = text(&Template::parse(key)?.render(globals, None)?);
                Ok((key, render(item, globals, escape)?))
            });
            let mut out = Map::new();
            out.extend(within(items, |(key, item)| key.len() + size(item))?);
            Value::Object(out)
        }
        other => other.clone(),
    })
}

/// As it is put into text: nothing for null, and JSON for lists and objects.
pub fn text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn check_size(size: usize) -> Result<(), TemplateError> {
    match size > MAX_OUTPUT {
        true => wrong("The result is longer than 1 MB."),
        false => Ok(()),
    }
}

/// About the memory of a value.
fn size(value: &Value) -> usize {
    let inner = match value {
        Value::String(text) => text.len(),
        Value::Array(items) => items.iter().map(size).sum(),
        Value::Object(items) => items.iter().map(|(key, item)| key.len() + size(item)).sum(),
        _ => 0,
    };
    inner + 32
}

fn within<T>(
    items: impl Iterator<Item = Result<T, TemplateError>>,
    size: impl Fn(&T) -> usize,
) -> Result<Vec<T>, TemplateError> {
    let mut sum = 0;
    let items = items.map(|item| {
        let item = item?;
        sum += size(&item);
        match sum > MAX_VALUE {
            true => wrong("The result is longer than 8 MB."),
            false => Ok(item),
        }
    });
    items.collect()
}

struct Parser {
    chars: Vec<char>,
    at: usize,
}

impl Parser {
    fn new(text: &str) -> Self {
        Self {
            chars: text.chars().collect(),
            at: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn fail<T>(&self, message: &str) -> Result<T, TemplateError> {
        wrong(format!("{message} (at character {})", self.at + 1))
    }

    /// Until `end`, or all of it.
    fn template(&mut self, end: Option<char>, depth: usize) -> Result<Template, TemplateError> {
        let mut parts = vec![];
        let mut text = String::new();
        loop {
            let Some(next) = self.peek() else {
                match end {
                    Some(_) => return self.fail("The text has no closing quote."),
                    None => break,
                }
            };
            self.at += 1;
            match next {
                next if Some(next) == end => break,
                '\\' => match self.peek() {
                    Some(brace @ ('{' | '}')) => {
                        self.at += 1;
                        text.push(brace);
                    }
                    Some(_) if end.is_some() => text.push(self.escaped()?),
                    _ => text.push('\\'),
                },
                '{' => {
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    let expr = self.expression(depth + 1)?;
                    if !self.take("}") {
                        return self.fail(
                            "Expected `}` at the end of the expression. Write `\\{` for a bracket \
                             in the text.",
                        );
                    }
                    parts.push(Part::Value(expr));
                }
                other => text.push(other),
            }
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(Template(parts))
    }

    /// After a backslash in quotes.
    fn escaped(&mut self) -> Result<char, TemplateError> {
        let Some(next) = self.peek() else {
            return self.fail("The text has no closing quote.");
        };
        self.at += 1;
        Ok(match next {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            '0' => '\0',
            other => other,
        })
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn starts_with(&self, token: &str) -> bool {
        let mut at = self.at;
        token.chars().all(|expected| {
            at += 1;
            self.chars.get(at - 1) == Some(&expected)
        })
    }

    fn take(&mut self, token: &str) -> bool {
        self.skip_space();
        let found = self.starts_with(token);
        if found {
            self.at += token.chars().count();
        }
        found
    }

    /// A word in any case, such as `and`.
    fn word(&mut self, word: &str) -> bool {
        self.skip_space();
        let end = self.at + word.len();
        let Some(found) = self.chars.get(self.at..end) else {
            return false;
        };
        let same = found
            .iter()
            .zip(word.chars())
            .all(|(a, b)| a.eq_ignore_ascii_case(&b));
        let ends = !self.chars.get(end).is_some_and(|next| is_name(*next));
        if same && ends {
            self.at = end;
        }
        same && ends
    }

    fn expression(&mut self, depth: usize) -> Result<Expr, TemplateError> {
        if depth > MAX_DEPTH {
            return self.fail("The expression is nested too deeply.");
        }
        let condition = self.binary(0, depth)?;
        self.skip_space();
        if self.peek() != Some('?') {
            return Ok(condition);
        }
        self.at += 1;
        let yes = self.expression(depth + 1)?;
        if !self.take(":") {
            return self.fail("Expected `:` and the other value.");
        }
        let no = self.expression(depth + 1)?;
        Ok(Expr::Choice(Box::new([condition, yes, no])))
    }

    /// The operator of this level, from the weakest on.
    fn operator(&mut self, level: usize) -> Option<Op> {
        let tokens = |parser: &mut Self, list: &[(&str, Op)]| {
            let found = list.iter().find(|(token, _)| parser.take(token));
            found.map(|(_, op)| *op)
        };
        match level {
            0 => self.word("or").then_some(Op::Or),
            1 => self.word("and").then_some(Op::And),
            2 => self.take("??").then_some(Op::Coalesce),
            3 => {
                let before = self.at;
                if self.word("not") {
                    for (word, op) in [
                        ("in", Op::NotIn),
                        ("like", Op::NotLike(false)),
                        ("ilike", Op::NotLike(true)),
                    ] {
                        if self.word(word) {
                            return Some(op);
                        }
                    }
                    self.at = before;
                    return None;
                }
                for (word, op) in [
                    ("in", Op::In),
                    ("like", Op::Like(false)),
                    ("ilike", Op::Like(true)),
                ] {
                    if self.word(word) {
                        return Some(op);
                    }
                }
                let list = [
                    ("==", Op::Equal),
                    ("!=", Op::NotEqual),
                    ("<=", Op::LessEqual),
                    (">=", Op::GreaterEqual),
                    ("<", Op::Less),
                    (">", Op::Greater),
                    ("=", Op::Equal),
                ];
                tokens(self, &list)
            }
            4 => tokens(self, &[("+", Op::Add), ("-", Op::Subtract)]),
            _ => {
                let list = [("*", Op::Multiply), ("/", Op::Divide), ("%", Op::Remainder)];
                tokens(self, &list)
            }
        }
    }

    fn binary(&mut self, level: usize, depth: usize) -> Result<Expr, TemplateError> {
        if level > 5 {
            return self.unary(depth);
        }
        // `not` binds weaker than comparisons.
        if level == 2 && self.word("not") {
            if depth > MAX_DEPTH {
                return self.fail("The expression is nested too deeply.");
            }
            return Ok(Expr::Not(Box::new(self.binary(2, depth + 1)?)));
        }
        let mut left = self.binary(level + 1, depth)?;
        let mut count = 0;
        while let Some(op) = self.operator(level) {
            count += 1;
            if count > 200 {
                return self.fail("The expression is too long.");
            }
            let right = self.binary(level + 1, depth)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn unary(&mut self, depth: usize) -> Result<Expr, TemplateError> {
        if depth > MAX_DEPTH {
            return self.fail("The expression is nested too deeply.");
        }
        if self.take("-") {
            return Ok(Expr::Negative(Box::new(self.unary(depth + 1)?)));
        }
        let mut expr = self.primary(depth)?;
        let mut count = 0;
        loop {
            count += 1;
            if count > MAX_DEPTH {
                return self.fail("The expression is too long.");
            }
            self.skip_space();
            // `a?.b`, but not `a ? .5 : 1`.
            let optional = self.starts_with("?.");
            if optional {
                self.at += 1;
            }
            if self.take(".") {
                let key = match self.peek() {
                    Some('[') => continue,
                    Some(quote @ ('"' | '`')) => {
                        self.at += 1;
                        self.quoted(quote)?
                    }
                    _ => self.name(),
                };
                if key.is_empty() {
                    return self.fail("Expected a name after the point.");
                }
                expr = Expr::Field(Box::new(expr), Box::new(Expr::Literal(key.into())));
            } else if self.take("[") {
                let key = self.expression(depth + 1)?;
                if !self.take("]") {
                    return self.fail("Expected `]`.");
                }
                expr = Expr::Field(Box::new(expr), Box::new(key));
            } else {
                return Ok(expr);
            }
        }
    }

    fn name(&mut self) -> String {
        let start = self.at;
        while self.peek().is_some_and(is_name) {
            self.at += 1;
        }
        self.chars[start..self.at].iter().collect()
    }

    fn quoted(&mut self, quote: char) -> Result<String, TemplateError> {
        let mut out = String::new();
        loop {
            let Some(next) = self.peek() else {
                return self.fail("The text has no closing quote.");
            };
            self.at += 1;
            match next {
                '\\' => out.push(self.escaped()?),
                // Twice is one of it.
                next if next == quote && self.peek() == Some(quote) => {
                    self.at += 1;
                    out.push(quote);
                }
                next if next == quote => return Ok(out),
                other => out.push(other),
            }
        }
    }

    fn list(&mut self, end: &str, depth: usize) -> Result<Vec<Expr>, TemplateError> {
        let mut items = vec![];
        loop {
            if self.take(end) {
                return Ok(items);
            }
            if !items.is_empty() && !self.take(",") {
                return self.fail(&format!("Expected `,` or `{end}`."));
            }
            if self.take(end) {
                return Ok(items);
            }
            items.push(self.expression(depth + 1)?);
        }
    }

    fn primary(&mut self, depth: usize) -> Result<Expr, TemplateError> {
        self.skip_space();
        let Some(next) = self.peek() else {
            return self.fail("The expression ends too early.");
        };
        match next {
            '\'' => {
                self.at += 1;
                return Ok(Expr::Literal(self.quoted('\'')?.into()));
            }
            'f' if self.starts_with("f'") => {
                self.at += 2;
                return Ok(Expr::Text(self.template(Some('\''), depth + 1)?));
            }
            '"' => return self.fail("Write text in single quotes."),
            '(' => {
                self.at += 1;
                let inner = self.expression(depth + 1)?;
                return match self.take(")") {
                    true => Ok(inner),
                    false => self.fail("Expected `)`."),
                };
            }
            '[' => {
                self.at += 1;
                return Ok(Expr::Array(self.list("]", depth)?));
            }
            '{' => {
                self.at += 1;
                return self.object(depth);
            }
            '0'..='9' => return self.number(),
            _ => {}
        }
        let name = self.name();
        match name.to_ascii_lowercase().as_str() {
            "" => return self.fail(&format!("`{next}` is not expected here.")),
            "true" => return Ok(Expr::Literal(true.into())),
            "false" => return Ok(Expr::Literal(false.into())),
            "null" => return Ok(Expr::Literal(Value::Null)),
            _ => {}
        }
        if self.take("(") {
            let known = FUNCTIONS.iter().find(|(known, ..)| *known == name);
            let Some((known, least, most)) = known else {
                return self.fail(&format!("There is no function `{name}`."));
            };
            let arguments = self.list(")", depth)?;
            if !(*least..=*most).contains(&arguments.len()) {
                return self.fail(&format!("`{name}` takes {least} to {most} arguments."));
            }
            return Ok(Expr::Call(known, arguments));
        }
        match ROOTS.contains(&name.as_str()) {
            true => Ok(Expr::Root(name)),
            false => self.fail(&format!(
                "`{name}` is not known. Start with event, person, groups, project or source, and \
                 write text in single quotes."
            )),
        }
    }

    fn object(&mut self, depth: usize) -> Result<Expr, TemplateError> {
        let mut items = vec![];
        loop {
            if self.take("}") {
                return Ok(Expr::Object(items));
            }
            if !items.is_empty() && !self.take(",") {
                return self.fail("Expected `,` or `}`.");
            }
            if self.take("}") {
                return Ok(Expr::Object(items));
            }
            let key = self.expression(depth + 1)?;
            if !self.take(":") {
                return self.fail("Expected `:` and a value.");
            }
            items.push((key, self.expression(depth + 1)?));
        }
    }

    fn number(&mut self) -> Result<Expr, TemplateError> {
        let start = self.at;
        while self.peek().is_some_and(|next| next.is_ascii_digit()) {
            self.at += 1;
        }
        let digit = |at: usize| self.chars.get(at).is_some_and(char::is_ascii_digit);
        if self.peek() == Some('.') && digit(self.at + 1) {
            self.at += 1;
            while self.peek().is_some_and(|next| next.is_ascii_digit()) {
                self.at += 1;
            }
        }
        let text: String = self.chars[start..self.at].iter().collect();
        let whole = text.parse::<i64>().map(Value::from);
        match whole.or_else(|_| text.parse::<f64>().map(from_float)) {
            Ok(value) => Ok(Expr::Literal(value)),
            Err(_) => self.fail("This is not a number."),
        }
    }
}

fn is_name(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

fn from_float(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 9e15 {
        return (number as i64).into();
    }
    Number::from_f64(number).map_or(Value::Null, Value::Number)
}

fn to_float(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        Value::Bool(value) => Some(f64::from(u8::from(*value))),
        _ => None,
    }
}

fn is_true(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(items) => !items.is_empty(),
    }
}

fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(items) => items.is_empty(),
        Value::Bool(value) => !value,
        Value::Number(number) => number.as_f64() == Some(0.0),
    }
}

fn is_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Number(_), Value::String(_)) | (Value::String(_), Value::Number(_)) => {
            to_float(a).is_some() && to_float(a) == to_float(b)
        }
        _ => a == b,
    }
}

/// `%` stands for any text and `_` for one character.
fn is_like(text: &str, pattern: &str, any_case: bool) -> bool {
    let prepare = |text: &str| -> Vec<char> {
        match any_case {
            true => text.to_lowercase().chars().collect(),
            false => text.chars().collect(),
        }
    };
    let (text, pattern) = (prepare(text), prepare(pattern));
    let (mut t, mut p) = (0, 0);
    // Where to go on if what follows the last `%` does not fit.
    let mut last: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('%') => {
                last = Some((p + 1, t));
                p += 1;
            }
            Some(&expected) if expected == '_' || expected == text[t] => {
                p += 1;
                t += 1;
            }
            _ => {
                let Some((after, from)) = last else {
                    return false;
                };
                last = Some((after, from + 1));
                p = after;
                t = from + 1;
            }
        }
    }
    pattern[p..].iter().all(|rest| *rest == '%')
}

pub fn to_time(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::Number(number) => {
            let number = number.as_f64()?;
            DateTime::from_timestamp_micros((number * 1e6) as i64)
        }
        Value::String(text) => {
            let text = text.trim();
            if let Ok(time) = DateTime::parse_from_rfc3339(text) {
                return Some(time.to_utc());
            }
            for format in ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S%.f"] {
                if let Ok(time) = NaiveDateTime::parse_from_str(text, format) {
                    return Some(time.and_utc());
                }
            }
            let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
            Some(date.and_hms_opt(0, 0, 0)?.and_utc())
        }
        _ => None,
    }
}

/// With ClickHouse's letters.
fn format_time(time: DateTime<chrono_tz::Tz>, format: &str) -> Result<String, TemplateError> {
    let mut out = String::new();
    let mut letters = format.chars();
    while let Some(letter) = letters.next() {
        if letter != '%' {
            out.push(letter);
            continue;
        }
        let same = match letters.next() {
            Some('Y') => "%Y",
            Some('y') => "%y",
            Some('m') => "%m",
            Some('c') => "%-m",
            Some('d') => "%d",
            Some('e') => "%e",
            Some('H') => "%H",
            Some('I' | 'h') => "%I",
            Some('i') => "%M",
            Some('s' | 'S') => "%S",
            Some('p') => "%p",
            Some('a') => "%a",
            Some('W') => "%A",
            Some('b') => "%b",
            Some('M') => "%B",
            Some('F') => "%Y-%m-%d",
            Some('T') => "%H:%M:%S",
            Some('R') => "%H:%M",
            Some('z') => "%z",
            Some('%') => "%%",
            other => {
                let other = other.map(String::from).unwrap_or_default();
                return wrong(format!("formatDateTime does not know `%{other}`."));
            }
        };
        let _ = write!(out, "{}", time.format(same));
    }
    Ok(out)
}

impl Expr {
    fn uses(&self, root: &str) -> bool {
        match self {
            Self::Literal(_) => false,
            Self::Root(name) => name == root,
            Self::Field(a, b) | Self::Binary(_, a, b) => a.uses(root) || b.uses(root),
            Self::Array(items) | Self::Call(_, items) => items.iter().any(|item| item.uses(root)),
            Self::Object(items) => items.iter().any(|(k, v)| k.uses(root) || v.uses(root)),
            Self::Not(inner) | Self::Negative(inner) => inner.uses(root),
            Self::Choice(parts) => parts.iter().any(|part| part.uses(root)),
            Self::Text(template) => template.uses(root),
        }
    }

    fn eval(&self, globals: &Value) -> Result<Value, TemplateError> {
        Ok(match self {
            Self::Literal(value) => value.clone(),
            Self::Root(name) => globals.get(name).cloned().unwrap_or_default(),
            Self::Field(..) => self.find(globals)?.into_owned(),
            Self::Array(items) => {
                let items = items.iter().map(|item| item.eval(globals));
                Value::Array(within(items, size)?)
            }
            Self::Object(items) => {
                let items = items
                    .iter()
                    .map(|(key, value)| Ok((text(&key.eval(globals)?), value.eval(globals)?)));
                let mut out = Map::new();
                out.extend(within(items, |(key, value)| key.len() + size(value))?);
                Value::Object(out)
            }
            Self::Not(inner) => (!is_true(&inner.eval(globals)?)).into(),
            Self::Negative(inner) => {
                let value = inner.eval(globals)?;
                to_float(&value).map_or(Value::Null, |number| from_float(-number))
            }
            Self::Binary(op, a, b) => binary(*op, a, b, globals)?,
            Self::Choice(parts) => {
                let [condition, yes, no] = &**parts;
                match is_true(&condition.eval(globals)?) {
                    true => yes.eval(globals)?,
                    false => no.eval(globals)?,
                }
            }
            Self::Text(template) => text(&template.render(globals, None)?).into(),
            Self::Call(name, arguments) => call(name, arguments, globals)?,
        })
    }

    /// Fields without a copy of what they are in, which can be all of an event.
    fn find<'a>(&self, globals: &'a Value) -> Result<std::borrow::Cow<'a, Value>, TemplateError> {
        use std::borrow::Cow;
        match self {
            Self::Root(name) => Ok(Cow::Borrowed(globals.get(name).unwrap_or(&Value::Null))),
            Self::Field(object, key) => {
                let key = key.eval(globals)?;
                Ok(match object.find(globals)? {
                    Cow::Borrowed(object) => {
                        field(object, &key).map_or_else(|| Cow::Owned(Value::Null), Cow::Borrowed)
                    }
                    Cow::Owned(object) => {
                        Cow::Owned(field(&object, &key).cloned().unwrap_or_default())
                    }
                })
            }
            other => Ok(Cow::Owned(other.eval(globals)?)),
        }
    }
}

/// Lists start at 1, and negative numbers count from the end.
fn field<'a>(object: &'a Value, key: &Value) -> Option<&'a Value> {
    match object {
        Value::Object(items) => items.get(&text(key)),
        Value::Array(items) => {
            let index = key.as_i64()?;
            let index = match index {
                1.. => usize::try_from(index - 1).ok()?,
                0 => return None,
                _ => items.len().checked_sub(usize::try_from(-index).ok()?)?,
            };
            items.get(index)
        }
        _ => None,
    }
}

fn contains(list: &Value, item: &Value) -> bool {
    match list {
        Value::Array(items) => items.iter().any(|other| is_equal(other, item)),
        Value::Object(items) => items.contains_key(&text(item)),
        _ => false,
    }
}

fn binary(op: Op, a: &Expr, b: &Expr, globals: &Value) -> Result<Value, TemplateError> {
    let left = a.eval(globals)?;
    match op {
        Op::Or if is_true(&left) => return Ok(true.into()),
        Op::And if !is_true(&left) => return Ok(false.into()),
        Op::Coalesce if !left.is_null() => return Ok(left),
        _ => {}
    }
    let right = b.eval(globals)?;
    let order = || match (&left, &right) {
        (Value::String(a), Value::String(b)) => Some(a.cmp(b)),
        _ => to_float(&left)?.partial_cmp(&to_float(&right)?),
    };
    let calculate = |with: fn(f64, f64) -> f64| {
        let numbers = to_float(&left).zip(to_float(&right));
        numbers.map_or(Value::Null, |(a, b)| from_float(with(a, b)))
    };
    Ok(match op {
        Op::Or | Op::And => is_true(&right).into(),
        Op::Coalesce => right,
        Op::Equal => is_equal(&left, &right).into(),
        Op::NotEqual => (!is_equal(&left, &right)).into(),
        Op::Less => order().is_some_and(|order| order.is_lt()).into(),
        Op::LessEqual => order().is_some_and(|order| order.is_le()).into(),
        Op::Greater => order().is_some_and(|order| order.is_gt()).into(),
        Op::GreaterEqual => order().is_some_and(|order| order.is_ge()).into(),
        Op::In => contains(&right, &left).into(),
        Op::NotIn => (!contains(&right, &left)).into(),
        Op::Like(any) => is_like(&text(&left), &text(&right), any).into(),
        Op::NotLike(any) => (!is_like(&text(&left), &text(&right), any)).into(),
        Op::Add => calculate(|a, b| a + b),
        Op::Subtract => calculate(|a, b| a - b),
        Op::Multiply => calculate(|a, b| a * b),
        Op::Divide => calculate(|a, b| a / b),
        Op::Remainder => calculate(|a, b| a % b),
    })
}

fn percent_encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte.into());
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn call(name: &str, arguments: &[Expr], globals: &Value) -> Result<Value, TemplateError> {
    // These do not look at all of their arguments.
    match (name, arguments) {
        ("if", [condition, yes, no]) => {
            return match is_true(&condition.eval(globals)?) {
                true => yes.eval(globals),
                false => no.eval(globals),
            };
        }
        ("coalesce" | "ifNull", _) => {
            for argument in arguments {
                let value = argument.eval(globals)?;
                if !value.is_null() {
                    return Ok(value);
                }
            }
            return Ok(Value::Null);
        }
        _ => {}
    }
    let values: Vec<Value> = arguments
        .iter()
        .map(|argument| argument.eval(globals))
        .collect::<Result<_, _>>()?;
    let null = Value::Null;
    let value = |index: usize| values.get(index).unwrap_or(&null);
    let word = |index: usize| text(value(index));
    let whole = |index: usize| to_float(value(index)).map(|number| number as i64);
    let result: Value = match name {
        "arrayStringConcat" => {
            let items = value(0).as_array().map(Vec::as_slice).unwrap_or_default();
            let items: Vec<String> = items.iter().map(text).collect();
            items.join(&word(1)).into()
        }
        "base64Decode" => {
            let word = word(0);
            let bytes = STANDARD
                .decode(&word)
                .or_else(|_| URL_SAFE_NO_PAD.decode(&word));
            let text = bytes.ok().and_then(|bytes| String::from_utf8(bytes).ok());
            text.map_or(Value::Null, Value::from)
        }
        "base64Encode" => STANDARD.encode(word(0)).into(),
        "concat" => values.iter().map(text).collect::<String>().into(),
        "empty" => is_empty(value(0)).into(),
        "notEmpty" => (!is_empty(value(0))).into(),
        "not" => (!is_true(value(0))).into(),
        "encodeURLComponent" => percent_encoded(&word(0)).into(),
        "formatDateTime" => {
            let Some(time) = to_time(value(0)) else {
                return Ok(Value::Null);
            };
            let zone = match word(2) {
                zone if zone.is_empty() => chrono_tz::UTC,
                zone => zone
                    .parse()
                    .map_err(|_| TemplateError(format!("There is no time zone `{zone}`.")))?,
            };
            format_time(time.with_timezone(&zone), &word(1))?.into()
        }
        "has" => contains(value(0), value(1)).into(),
        "jsonParse" => {
            let text = word(0);
            if app_core::json::weight(&text) > MAX_PARSED {
                return wrong("The JSON for `jsonParse` has too many values.");
            }
            serde_json::from_str(&text).unwrap_or_default()
        }
        "jsonStringify" => match values.len() {
            1 => value(0).to_string().into(),
            _ => serde_json::to_string_pretty(value(0))
                .unwrap_or_default()
                .into(),
        },
        "keys" => match value(0) {
            Value::Object(items) => items.keys().cloned().map(Value::from).collect(),
            _ => Value::Array(vec![]),
        },
        "values" => match value(0) {
            Value::Object(items) => items.values().cloned().collect(),
            other => other.clone(),
        },
        "length" => match value(0) {
            Value::Null => 0.into(),
            Value::Array(items) => items.len().into(),
            Value::Object(items) => items.len().into(),
            other => text(other).chars().count().into(),
        },
        "lower" => word(0).to_lowercase().into(),
        "upper" => word(0).to_uppercase().into(),
        "trim" => word(0).trim().into(),
        "now" => Utc::now()
            .to_rfc3339_opts(SecondsFormat::Millis, true)
            .into(),
        "replaceAll" | "replaceOne" => {
            let (text, from, to) = (word(0), word(1), word(2));
            if from.is_empty() {
                return Ok(text.into());
            }
            let most = if name == "replaceOne" { 1 } else { usize::MAX };
            let count = text.matches(&from).take(most).count();
            check_size(text.len() + count.saturating_mul(to.len()))?;
            text.replacen(&from, &to, most).into()
        }
        "round" => {
            let scale = 10f64.powi(whole(1).unwrap_or(0).clamp(0, 12) as i32);
            let number = to_float(value(0));
            number.map_or(Value::Null, |it| from_float((it * scale).round() / scale))
        }
        "sha256Hex" => hex(&Sha256::digest(word(0))).into(),
        "splitByString" => {
            let (separator, text) = (word(0), word(1));
            match separator.is_empty() {
                true => text.chars().map(String::from).map(Value::from).collect(),
                false => text.split(&separator).map(Value::from).collect(),
            }
        }
        "substring" => {
            let from = whole(1).unwrap_or(1).max(1) as usize - 1;
            let most = whole(2).map_or(usize::MAX, |most| most.max(0) as usize);
            let text = word(0);
            text.chars()
                .skip(from)
                .take(most)
                .collect::<String>()
                .into()
        }
        "toFloat" => to_float(value(0)).map_or(Value::Null, from_float),
        "toInt" => whole(0).map_or(Value::Null, Value::from),
        "toString" => word(0).into(),
        "toUnixTimestamp" => to_time(value(0)).map_or(Value::Null, |it| it.timestamp().into()),
        _ => return wrong(format!("There is no function `{name}`.")),
    };
    if let Value::String(text) = &result {
        check_size(text.len())?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn globals() -> Value {
        json!({
            "event": {"event": "order", "timestamp": "2026-12-22T09:05:07.123Z", "properties": {
                "$current_url": "https://a.example/x?y=1", "total": 41.5, "items": ["a", "b"],
                "nested": {"deep key": "x"}, "count": 3, "text": "5"}},
            "person": {"name": "Ann <b>", "properties": {"email": "ann@example.com"}},
        })
    }

    fn run(template: &str) -> Value {
        Template::parse(template)
            .unwrap()
            .render(&globals(), None)
            .unwrap()
    }

    #[test]
    fn text_with_values() {
        for (template, expected) in [
            ("plain", json!("plain")),
            ("", json!("")),
            (
                "{event.event} by {person.name}!",
                json!("order by Ann <b>!"),
            ),
            ("\\{not\\} \\n", json!("{not} \\n")),
            // One expression keeps its type.
            ("{event.properties.total}", json!(41.5)),
            ("{event.properties.items}", json!(["a", "b"])),
            ("total {event.properties.total}", json!("total 41.5")),
            ("[{event.properties.missing}]", json!("[]")),
            (
                "{event.properties.$current_url}",
                json!("https://a.example/x?y=1"),
            ),
            ("{event.properties.nested['deep key']}", json!("x")),
            ("{event.properties.nested.\"deep key\"}", json!("x")),
            ("{event.missing?.a.b}", json!(null)),
            (
                "{event.properties.items[1]}{event.properties.items[-1]}",
                json!("ab"),
            ),
            (
                "{ {'a': event.event, 'b': [1, 2.5]} }",
                json!({"a": "order", "b": [1, 2.5]}),
            ),
        ] {
            assert_eq!(run(template), expected, "{template}");
        }
    }

    #[test]
    fn expressions() {
        for (expression, expected) in [
            (
                "person.properties.name ?? person.properties.email ?? 'nobody'",
                json!("ann@example.com"),
            ),
            ("1 + 2 * 3 - 4 / 2", json!(5)),
            ("7 % 4 == 3 and not false or false", json!(true)),
            ("not event.properties.count > 5", json!(true)),
            ("event.properties.count > 2 ? 'many' : 'few'", json!("many")),
            ("event.properties.missing ? 1 : -1", json!(-1)),
            ("event.properties.text == 5", json!(true)),
            ("'a' in event.properties.items", json!(true)),
            ("'z' not in event.properties.items", json!(true)),
            (
                "person.name like 'Ann%' and person.name ilike '%<B_'",
                json!(true),
            ),
            ("person.name not like '%x%'", json!(true)),
            ("f'{event.event}: {1 + 1}\\n'", json!("order: 2\n")),
            ("'it''s \\'ok\\''", json!("it's 'ok'")),
            ("concat('a', null, 1, true)", json!("a1true")),
            ("upper(substring('hello', 2, 3))", json!("ELL")),
            ("replaceAll('a-b-c', '-', '')", json!("abc")),
            ("splitByString(',', 'a,b')", json!(["a", "b"])),
            (
                "arrayStringConcat(event.properties.items, '+')",
                json!("a+b"),
            ),
            ("length(event.properties.items) + length('é')", json!(3)),
            (
                "jsonParse(jsonStringify(event.properties.nested))",
                json!({"deep key": "x"}),
            ),
            ("encodeURLComponent('a b/ü')", json!("a%20b%2F%C3%BC")),
            ("base64Decode(base64Encode('ü'))", json!("ü")),
            (
                "sha256Hex('abc')",
                json!("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            ),
            (
                "formatDateTime(event.timestamp, '%Y-%m-%d %H:%i:%s')",
                json!("2026-12-22 09:05:07"),
            ),
            (
                "formatDateTime(event.timestamp, '%H:%i', 'Europe/Berlin')",
                json!("10:05"),
            ),
            ("toUnixTimestamp('2026-12-22')", json!(1_797_897_600)),
            ("toInt('42') + toFloat('0.5')", json!(42.5)),
            ("round(2.346, 2)", json!(2.35)),
            (
                "if(empty(event.properties.missing), 'none', 'some')",
                json!("none"),
            ),
        ] {
            assert_eq!(run(&format!("{{{expression}}}")), expected, "{expression}");
        }
    }

    #[test]
    fn mistakes_are_found_when_saving() {
        for (template, part) in [
            ("{event.event", "Expected `}`"),
            ("{}", "not expected"),
            ("{\"a\": 1}", "single quotes"),
            ("{foo.bar}", "`foo` is not known"),
            ("{explode(1)}", "no function `explode`"),
            ("{upper()}", "takes 1 to 1"),
            ("{event.}", "a name"),
            ("{'open}", "closing quote"),
            ("{1 ? 2}", "Expected `:`"),
        ] {
            let error = check(&json!({"a": [template]})).unwrap_err();
            assert!(error.0.contains(part), "{template}: {error}");
        }
        let deep = format!("{{{}1{}}}", "(".repeat(5000), ")".repeat(5000));
        assert!(Template::parse(&deep).is_err());
        let deep = format!("{{{}1}}", "not ".repeat(5000));
        assert!(Template::parse(&deep).is_err());
        let deep = format!("{{{}1}}", "- ".repeat(5000));
        assert!(Template::parse(&deep).is_err());
    }

    /// 20,000 times the event, in 120 KB of input.
    #[test]
    fn an_event_cannot_be_multiplied() {
        let globals = json!({"event": {"text": "x".repeat(100_000)}});
        let list = format!("{{jsonStringify([{}])}}", "event,".repeat(1000));
        let object = format!("{{ {{{}}} }}", "now(): event,".repeat(1000));
        let fields = (0..1000).map(|n| (n.to_string(), json!("{event}")));
        for input in [
            json!(list),
            json!(object.replace("now()", "event.text")),
            json!(vec!["{event}"; 1000]),
            Value::Object(fields.collect()),
        ] {
            // Keys that are the same count as well.
            let error = render(&input, &globals, None).unwrap_err();
            assert!(error.0.contains("longer than"), "{error}");
        }
        assert!(render(&json!(vec!["{event}"; 10]), &globals, None).is_ok());
    }

    #[test]
    fn text_with_too_many_values_is_not_parsed() {
        let parse = |json: String| {
            let globals = json!({"event": {"text": json}});
            render(&json!("{length(jsonParse(event.text))}"), &globals, None)
        };
        let list = |item: &str, count| format!("[{}]", vec![item; count].join(","));
        assert_eq!(parse(list("[]", 1000)).unwrap(), json!(1000));
        assert!(
            parse(list("{}", 100_000))
                .unwrap_err()
                .0
                .contains("too many")
        );
        assert_eq!(
            parse(list(&format!("{:?}", "x".repeat(10_000)), 1000)).unwrap(),
            json!(1000)
        );
    }

    #[test]
    fn whole_inputs() {
        let input = json!({"{event.event}": ["{event.properties.count}", 1, null],
            "text": "{person.name}"});
        let escape: Escape = |text| text.replace('<', "&lt;");
        let found = render(&input, &globals(), Some(escape)).unwrap();
        assert_eq!(found, json!({"order": [3, 1, null], "text": "Ann &lt;b>"}));
        assert!(uses(&input, "person") && !uses(&input, "groups"));
    }
}
