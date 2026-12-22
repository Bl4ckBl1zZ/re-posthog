//! Splits query text into tokens.

use super::error::{Error, Result, Span};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Token {
    /// A name or keyword, as written.
    Word(String),
    /// A name in backticks or double quotes: never a keyword.
    Quoted(String),
    String(String),
    /// Digits as written, such as `12`, `1.5e3` or `0xFF`.
    Number(String),
    Symbol(&'static str),
    End,
}

#[derive(Debug, Clone)]
pub(crate) struct Spanned {
    pub token: Token,
    pub span: Span,
}

/// Longest first, so that `<=` is not read as `<`.
const SYMBOLS: [&str; 40] = [
    "!~*", "=~*", "->", "::", "||", "??", "?.", "=~", "!~", "~*", "==", "!=", "<>", "<=", ">=",
    "=", "<", ">", "~", "?", ":", "+", "-", "*", "/", "%", "(", ")", "[", "]", "{", "}", ",", ".",
    ";", "#", "@", "&", "|", "!",
];

pub(crate) fn tokenize(text: &str) -> Result<Vec<Spanned>> {
    let (tokens, error) = tokenize_lenient(text);
    error.map_or(Ok(tokens), Err)
}

/// Also returns the tokens before the first error, for the editor.
pub(crate) fn tokenize_lenient(text: &str) -> (Vec<Spanned>, Option<Error>) {
    let mut lexer = Lexer { text, at: 0 };
    let mut tokens: Vec<Spanned> = Vec::new();
    loop {
        let before = tokens.last().map(|last| &last.token);
        // In `t.1.2` the numbers are two keys, not `.1` or `1.2`.
        let key = matches!(before, Some(Token::Symbol("." | "?.")));
        let value = matches!(
            before,
            Some(Token::Word(_) | Token::Quoted(_) | Token::Number(_) | Token::Symbol(")" | "]"))
        );
        let end = tokens.last().map_or(0, |last| last.span.end);
        let next = lexer.skip_blank().and_then(|()| {
            let start = lexer.at;
            // `SELECT .5` has a space.
            let token = lexer.next(key, value && start == end)?;
            let span = Span::new(start, lexer.at);
            Ok(Spanned { token, span })
        });
        match next {
            Ok(token) => {
                let end = token.token == Token::End;
                tokens.push(token);
                if end {
                    return (tokens, None);
                }
            }
            Err(error) => return (tokens, Some(error)),
        }
    }
}

struct Lexer<'a> {
    text: &'a str,
    at: usize,
}

impl Lexer<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &str {
        let start = self.at;
        let rest = self.rest();
        self.at += rest.find(|c| !accept(c)).unwrap_or(rest.len());
        &self.text[start..self.at]
    }

    /// Spaces and comments.
    fn skip_blank(&mut self) -> Result<()> {
        loop {
            self.take_while(|c| c.is_whitespace() || c == '\u{feff}');
            if self.rest().starts_with("--") || self.rest().starts_with("//") {
                self.take_while(|c| c != '\n' && c != '\r');
            } else if self.rest().starts_with("/*") {
                let Some(length) = self.rest().find("*/") else {
                    let span = Span::new(self.at, self.text.len());
                    return Err(
                        Error::new("This comment is not closed.", span).suggest("Add `*/`.")
                    );
                };
                self.at += length + 2;
            } else {
                return Ok(());
            }
        }
    }

    fn next(&mut self, after_dot: bool, after_value: bool) -> Result<Token> {
        let start = self.at;
        let Some(first) = self.peek() else {
            return Ok(Token::End);
        };
        if first.is_ascii_alphabetic() || first == '_' || first == '$' {
            let word = self.take_while(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
            return Ok(Token::Word(word.to_owned()));
        }
        let second = self.rest().chars().nth(1);
        if first.is_ascii_digit()
            || (first == '.' && !after_value && second.is_some_and(|c| c.is_ascii_digit()))
        {
            return self.number(after_dot);
        }
        match first {
            '\'' => return Ok(Token::String(self.quoted('\'', "string")?)),
            '`' | '"' => {
                let name = self.quoted(first, "name")?;
                if name.is_empty() {
                    let span = Span::new(start, self.at);
                    return Err(Error::new("A quoted name cannot be empty.", span)
                        .suggest("Use single quotes for a string."));
                }
                return Ok(Token::Quoted(name));
            }
            _ => {}
        }
        let rest = self.rest();
        if let Some(symbol) = SYMBOLS.into_iter().find(|symbol| rest.starts_with(symbol)) {
            self.at += symbol.len();
            return Ok(Token::Symbol(symbol));
        }
        let span = Span::new(start, start + first.len_utf8());
        let error = Error::new(format!("Unexpected character `{first}`."), span);
        Err(match first {
            '‘' | '’' | '“' | '”' => error.suggest("Use straight quotes."),
            _ if first.is_alphabetic() => {
                error.suggest("Put names with other letters in backticks.")
            }
            _ => error,
        })
    }

    fn number(&mut self, after_dot: bool) -> Result<Token> {
        let start = self.at;
        let digits = |c: char| c.is_ascii_digit();
        if after_dot {
            self.take_while(digits);
        } else if self.rest().starts_with("0x") || self.rest().starts_with("0X") {
            self.at += 2;
            self.take_while(|c| c.is_ascii_hexdigit());
        } else {
            self.take_while(digits);
            if self.peek() == Some('.') {
                self.at += 1;
                self.take_while(digits);
            }
            if matches!(self.peek(), Some('e' | 'E')) {
                self.at += 1;
                if matches!(self.peek(), Some('+' | '-')) {
                    self.at += 1;
                }
                self.take_while(digits);
            }
        }
        // `12abc` is a typing error, not a number with an alias.
        let trailing = self.take_while(|c| c.is_alphanumeric() || c == '_' || c == '$');
        let trailing = !trailing.is_empty();
        let text = &self.text[start..self.at];
        if trailing || text.ends_with(['x', 'X', 'e', 'E', '+', '-']) && !text.starts_with("0x") {
            let message = format!("`{text}` is not a number.");
            return Err(Error::new(message, Span::new(start, self.at)));
        }
        Ok(Token::Number(text.to_owned()))
    }

    /// Text between quotes. The quote is written twice or after a backslash.
    fn quoted(&mut self, quote: char, what: &str) -> Result<String> {
        let start = self.at;
        self.at += 1;
        let mut out = String::new();
        while let Some(c) = self.peek() {
            self.at += c.len_utf8();
            if c == quote {
                if self.peek() != Some(quote) {
                    return Ok(out);
                }
                self.at += 1;
                out.push(quote);
            } else if c == '\\' {
                let Some(escaped) = self.peek() else { break };
                self.at += escaped.len_utf8();
                match escaped {
                    'a' => out.push('\u{7}'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'v' => out.push('\u{b}'),
                    '0' => out.push('\0'),
                    '\\' => out.push('\\'),
                    other if other == quote => out.push(quote),
                    // `'\d'` and `'50\%'` keep the backslash, for patterns.
                    other => out.extend(['\\', other]),
                }
            } else {
                out.push(c);
            }
        }
        let span = Span::new(start, self.text.len());
        let message = format!("This {what} is not closed.");
        Err(Error::new(message, span).suggest(format!("Add {quote} at its end.")))
    }
}
