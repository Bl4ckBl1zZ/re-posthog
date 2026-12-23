//! Formulas of trends: `(A + B) / 2 * 100`.

/// Arithmetic with series, which are letters.
#[derive(Debug, PartialEq)]
pub(crate) enum Formula {
    Number(f64),
    Series(usize),
    Negative(Box<Formula>),
    Operation(char, Box<Formula>, Box<Formula>),
}

struct Reader<'a> {
    rest: &'a str,
    series: usize,
    depth: usize,
}

impl Formula {
    /// `series` is the number of series there are.
    pub fn read(text: &str, series: usize) -> Result<Self, String> {
        let mut reader = Reader {
            rest: text,
            series,
            depth: 0,
        };
        let formula = reader.sum()?;
        match reader.peek() {
            None => Ok(formula),
            Some(_) => Err(format!(
                "The formula `{text}` is wrong at `{}`. It can have series, numbers and + - * / % ** ( ).",
                reader.rest
            )),
        }
    }

    pub fn value(&self, series: &[f64]) -> f64 {
        match self {
            Self::Number(number) => *number,
            Self::Series(index) => series.get(*index).copied().unwrap_or(0.0),
            Self::Negative(inner) => -inner.value(series),
            Self::Operation(op, left, right) => {
                let (left, right) = (left.value(series), right.value(series));
                let result = match op {
                    '+' => left + right,
                    '-' => left - right,
                    '*' => left * right,
                    '/' => left / right,
                    // The sign is that of the divisor.
                    '%' => left - right * (left / right).floor(),
                    _ => left.powf(right),
                };
                // Nothing divided by nothing.
                match result.is_finite() {
                    true => result,
                    false => 0.0,
                }
            }
        }
    }
}

impl Reader<'_> {
    fn peek(&mut self) -> Option<char> {
        self.rest = self.rest.trim_start();
        self.rest.chars().next()
    }

    fn take(&mut self, wanted: &[char]) -> Option<char> {
        let found = self.peek().filter(|c| wanted.contains(c))?;
        self.rest = &self.rest[1..];
        Some(found)
    }

    fn sum(&mut self) -> Result<Formula, String> {
        let mut left = self.product()?;
        while let Some(op) = self.take(&['+', '-']) {
            left = Formula::Operation(op, Box::new(left), Box::new(self.product()?));
        }
        Ok(left)
    }

    fn product(&mut self) -> Result<Formula, String> {
        let mut left = self.signed()?;
        while let Some(op) = self.take(&['*', '/', '%']) {
            left = Formula::Operation(op, Box::new(left), Box::new(self.signed()?));
        }
        Ok(left)
    }

    fn signed(&mut self) -> Result<Formula, String> {
        self.depth += 1;
        if self.depth > 100 {
            return Err("The formula is too deeply nested.".to_owned());
        }
        let value = match self.take(&['-', '+']) {
            Some('-') => Formula::Negative(Box::new(self.signed()?)),
            Some(_) => self.signed()?,
            None => {
                let base = self.atom()?;
                match self.peek() {
                    Some('*') if self.rest.starts_with("**") => {
                        self.rest = &self.rest[2..];
                        Formula::Operation('^', Box::new(base), Box::new(self.signed()?))
                    }
                    _ => base,
                }
            }
        };
        self.depth -= 1;
        Ok(value)
    }

    fn atom(&mut self) -> Result<Formula, String> {
        if self.take(&['(']).is_some() {
            let inner = self.sum()?;
            return match self.take(&[')']) {
                Some(_) => Ok(inner),
                None => Err("The formula has a `(` without its `)`.".to_owned()),
            };
        }
        let is_word = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '_';
        self.peek();
        let end = self.rest.find(|c| !is_word(c)).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        if let Ok(number) = word.parse::<f64>()
            && word.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        {
            self.rest = rest;
            return Ok(Formula::Number(number));
        }
        let letter = word.bytes().next().map(|c| c.to_ascii_lowercase());
        match (letter, word.len()) {
            (Some(letter @ b'a'..=b'z'), 1) => {
                let index = usize::from(letter - b'a');
                if index >= self.series {
                    return Err(format!(
                        "The formula has the series {}, but there are only {}.",
                        word.to_ascii_uppercase(),
                        self.series
                    ));
                }
                self.rest = rest;
                Ok(Formula::Series(index))
            }
            (None, _) => Err("The formula is not complete.".to_owned()),
            _ => Err(format!(
                "Formulas have only series, numbers and + - * / % ** ( ), not `{word}`."
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas() {
        let series = [6.0, 4.0, 0.0];
        for (text, expected) in [
            ("A + B", Ok(10.0)),
            ("a/B*100", Ok(150.0)),
            ("(A - B) / 2 ** 2", Ok(0.5)),
            ("-A ** 2", Ok(-36.0)),
            ("2 ** -1", Ok(0.5)),
            ("A / C", Ok(0.0)),
            ("-A % B", Ok(2.0)),
            ("1.5e1 + .5", Ok(15.5)),
            ("A + D", Err("only 3")),
            ("sum(A)", Err("not `sum`")),
            ("A +", Err("not complete")),
            ("(A", Err("without")),
            ("A B", Err("wrong at `B`")),
            ("A; B", Err("wrong at `; B`")),
        ] {
            let found = Formula::read(text, 3).map(|formula| formula.value(&series));
            match (found, expected) {
                (Ok(found), Ok(expected)) => {
                    assert!((found - expected).abs() < 1e-9, "{text} {found}")
                }
                (Err(found), Err(part)) => assert!(found.contains(part), "{text}: {found}"),
                (found, _) => panic!("{text}: {found:?}"),
            }
        }
    }
}
