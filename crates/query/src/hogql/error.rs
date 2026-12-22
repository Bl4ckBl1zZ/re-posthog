//! Errors that point at a place in the query text.

/// Byte offsets into the query text. `0..0` for parts that were built in code.
#[derive(Debug, Clone, Copy, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    /// From the start of `self` to the end of `other`.
    pub fn to(self, other: Self) -> Self {
        Self::new(self.start, other.end)
    }
}

/// Something is wrong with the query, and its author can fix it.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{message}")]
pub struct Error {
    pub message: String,
    pub span: Span,
    /// What to write instead.
    pub suggestion: Option<String>,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span,
            suggestion: None,
        }
    }

    pub fn suggest(mut self, suggestion: impl Into<String>) -> Self {
        self.suggestion = Some(suggestion.into());
        self
    }

    /// Adds "Did you mean" with the closest of `names`, if one is close.
    pub fn did_you_mean<'a>(self, name: &str, names: impl IntoIterator<Item = &'a str>) -> Self {
        match closest(name, names) {
            Some(close) => self.suggest(format!("Did you mean `{close}`?")),
            None => self,
        }
    }

    /// Message, suggestion and position, for people.
    pub fn describe(&self, text: &str) -> String {
        let mut out = self.message.clone();
        if self.span.end > 0 {
            let before = text.get(..self.span.start).unwrap_or(text);
            let line = before.matches('\n').count() + 1;
            let column = before.chars().rev().take_while(|c| *c != '\n').count() + 1;
            out.push_str(&format!(" (line {line}, column {column})"));
        }
        if let Some(suggestion) = &self.suggestion {
            out.push_str(&format!(" {suggestion}"));
        }
        out
    }
}

/// The name with the fewest edits, if it needs at most a third of its letters.
pub(crate) fn closest<'a>(name: &str, names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    // Long input is never a typo, and the comparison is quadratic.
    if name.len() > 60 {
        return None;
    }
    let lower = name.to_lowercase();
    let near = names
        .into_iter()
        .map(|other| (distance(&lower, &other.to_lowercase()), other));
    let (edits, best) = near.min_by_key(|(edits, other)| (*edits, other.len()))?;
    (edits <= (name.len() / 3).max(1)).then_some(best)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, right) in b.iter().enumerate() {
            let change = diagonal + usize::from(left != *right);
            diagonal = row[j + 1];
            row[j + 1] = change.min(diagonal + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}
