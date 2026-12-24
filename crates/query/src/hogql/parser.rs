//! Text to syntax tree. Recursive descent, with operator precedence for
//! expressions. Reading takes time in proportion to the length of the text, and
//! trees never get deeper than [`MAX_DEPTH`].

use std::collections::HashSet;

use super::ast::*;
use super::build;
use super::error::{Error, Result, Span};
use super::lexer::{Spanned, Token, tokenize};
use super::stack::with_stack;

const GAP: &str = "If this is a gap of a template, put your value in its place.";

/// Longer queries are refused.
pub const MAX_LENGTH: usize = 200_000;
/// Every pass over the tree is recursive, so its depth is limited. Lists,
/// `AND`, `OR` and `||` do not add depth.
pub const MAX_DEPTH: usize = 100;

/// Words that end an expression and cannot be a column or an alias by themselves.
const RESERVED: [&str; 54] = [
    "AND",
    "ANTI",
    "ARRAY",
    "AS",
    "ASC",
    "ASOF",
    "BETWEEN",
    "BY",
    "CASE",
    "CROSS",
    "DESC",
    "DISTINCT",
    "ELSE",
    "END",
    "EXCEPT",
    "FINAL",
    "FORMAT",
    "FROM",
    "FULL",
    "GLOBAL",
    "GROUP",
    "HAVING",
    "ILIKE",
    "IN",
    "INNER",
    "INTERSECT",
    "INTERVAL",
    "INTO",
    "IS",
    "JOIN",
    "LEFT",
    "LIKE",
    "LIMIT",
    "NOT",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "OUTER",
    "OVER",
    "PREWHERE",
    "QUALIFY",
    "RIGHT",
    "SAMPLE",
    "SELECT",
    "SEMI",
    "SETTINGS",
    "THEN",
    "UNION",
    "USING",
    "WHEN",
    "WHERE",
    "WINDOW",
    "WITH",
];

pub(crate) fn is_reserved(word: &str) -> bool {
    RESERVED
        .iter()
        .any(|other| other.eq_ignore_ascii_case(word))
}

/// A whole query. One `;` at the end is allowed.
pub fn parse_query(text: &str) -> Result<Query> {
    with_stack(|| {
        let mut parser = Parser::new(text)?;
        let query = parser.query()?;
        parser.symbol(";");
        parser.end()?;
        Ok(query)
    })
}

/// One expression, such as `properties.$browser = 'Chrome'`.
pub fn parse_expr(text: &str) -> Result<Expr> {
    with_stack(|| {
        let mut parser = Parser::new(text)?;
        let expr = parser.expr()?;
        parser.end()?;
        Ok(expr)
    })
}

/// An expression with an optional name, as after `SELECT`.
pub fn parse_column(text: &str) -> Result<Column> {
    with_stack(|| {
        let mut parser = Parser::new(text)?;
        let column = parser.column()?;
        parser.end()?;
        Ok(column)
    })
}

/// An expression with an optional direction, as after `ORDER BY`.
pub fn parse_order_by(text: &str) -> Result<OrderBy> {
    with_stack(|| {
        let mut parser = Parser::new(text)?;
        let order = parser.order_by_item()?;
        parser.end()?;
        Ok(order)
    })
}

/// `numbers(count)` and `numbers(first, count)`: a table with the column `number`.
fn numbers(mut args: Vec<Expr>, span: Span) -> Result<TableSource> {
    let count = args.pop();
    let (Some(count), first, None) = (count, args.pop(), args.pop()) else {
        return Err(Error::new("`numbers` takes 1 or 2 arguments.", span));
    };
    let range = match first {
        Some(first) => {
            let end = ExprKind::Arithmetic {
                op: ArithmeticOp::Add,
                left: Box::new(first.clone()),
                right: Box::new(count),
            };
            build::call("range", [first, end.into()])
        }
        None => build::call("range", [count]),
    };
    let column = Column {
        expr: build::call("arrayJoin", [range]),
        alias: Some("number".to_owned()),
    };
    let select = Select {
        columns: vec![column],
        ..Select::default()
    };
    Ok(TableSource::Query(Box::new(Query {
        with: vec![],
        body: Body::Select(Box::new(select)),
        order_by: vec![],
        limit_by: None,
        limit: None,
        offset: None,
        span,
    })))
}

struct Parser {
    text: String,
    tokens: Vec<Spanned>,
    at: usize,
    /// Calls that are open now.
    depth: usize,
    /// Height of the tallest tree that was read as part of the present one.
    height: usize,
}

/// How strongly operators bind, loosest first. The same order as PostHog.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Level {
    Ternary,
    Or,
    And,
    Not,
    Between,
    Nullish,
    Is,
    Compare,
    Add,
    Multiply,
    Unary,
}

impl Parser {
    fn new(text: &str) -> Result<Self> {
        if text.len() > MAX_LENGTH {
            let message = format!("The query is longer than {MAX_LENGTH} bytes.");
            return Err(Error::new(message, Span::new(0, text.len())));
        }
        Ok(Self {
            text: text.to_owned(),
            tokens: tokenize(text)?,
            at: 0,
            depth: 0,
            height: 0,
        })
    }

    // Tokens. The list ends with `End`, which is never consumed.

    fn peek(&self) -> &Token {
        self.peek_at(0)
    }

    fn peek_at(&self, ahead: usize) -> &Token {
        let last = self.tokens.len() - 1;
        &self.tokens[(self.at + ahead).min(last)].token
    }

    fn span(&self) -> Span {
        self.tokens[self.at].span
    }

    /// The span from `start` to the token before this one.
    fn since(&self, start: Span) -> Span {
        start.to(self.tokens[self.at.saturating_sub(1)].span)
    }

    fn advance(&mut self) -> Token {
        let token = self.peek().clone();
        if token != Token::End {
            self.at += 1;
        }
        token
    }

    fn is_symbol(&self, symbol: &str) -> bool {
        matches!(self.peek(), Token::Symbol(other) if *other == symbol)
    }

    fn symbol(&mut self, symbol: &str) -> bool {
        let found = self.is_symbol(symbol);
        self.at += usize::from(found);
        found
    }

    fn is_word_at(&self, ahead: usize, word: &str) -> bool {
        matches!(self.peek_at(ahead), Token::Word(other) if other.eq_ignore_ascii_case(word))
    }

    fn is_word(&self, word: &str) -> bool {
        self.is_word_at(0, word)
    }

    fn is_symbol_at(&self, ahead: usize, symbol: &str) -> bool {
        matches!(self.peek_at(ahead), Token::Symbol(other) if *other == symbol)
    }

    fn word(&mut self, word: &str) -> bool {
        self.words(&[word])
    }

    /// All of these words, or nothing.
    fn words(&mut self, words: &[&str]) -> bool {
        let mut all = words.iter().enumerate();
        let found = all.all(|(ahead, word)| self.is_word_at(ahead, word));
        if found {
            self.at += words.len();
        }
        found
    }

    fn expect(&mut self, symbol: &'static str) -> Result<()> {
        if self.symbol(symbol) {
            return Ok(());
        }
        Err(self.unexpected(&format!("`{symbol}`")))
    }

    fn expect_word(&mut self, word: &str) -> Result<()> {
        if self.word(word) {
            return Ok(());
        }
        Err(self.unexpected(&format!("`{word}`")))
    }

    fn end(&self) -> Result<()> {
        match self.peek() {
            Token::End => Ok(()),
            Token::Word(word) if ["select", "with"].contains(&word.to_lowercase().as_str()) => {
                Err(Error::new("A second query begins here.", self.span())
                    .suggest("Only one can run at a time."))
            }
            _ => Err(self.unexpected("the end of the query")),
        }
    }

    fn unexpected(&self, wanted: &str) -> Error {
        let found = match self.peek() {
            Token::End => "the text ends".to_owned(),
            Token::Word(word) | Token::Quoted(word) => format!("found `{}`", short(word)),
            Token::String(text) => format!("found the string '{}'", short(text)),
            Token::Number(number) => format!("found `{}`", short(number)),
            Token::Symbol(symbol) => format!("found `{symbol}`"),
        };
        let error = Error::new(format!("Expected {wanted}, but {found}."), self.span());
        match self.peek() {
            Token::Symbol("&") => error.suggest("Write `AND`."),
            Token::Symbol("|") => error.suggest("Write `OR`, or `||` to join strings."),
            Token::Symbol("!") => error.suggest("Write `NOT`."),
            Token::Symbol("#") => error.suggest("Comments start with `--`."),
            // `<name>`, `%(name)s` and `{{name}}`.
            Token::Symbol("<" | "%" | "{") => error.suggest(GAP),
            Token::Word(word) if is_reserved(word) => {
                error.suggest(format!("If `{word}` is a column, put it in backticks."))
            }
            _ => error,
        }
    }

    fn unsupported(&self, what: &str, instead: &str) -> Error {
        Error::new(format!("{what} is not supported."), self.span()).suggest(instead)
    }

    /// Runs `inner` one level deeper.
    fn nested<T>(&mut self, inner: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth == MAX_DEPTH {
            return Err(self.too_deep());
        }
        self.depth += 1;
        let result = self.beside(|parser| {
            let result = inner(parser)?;
            parser.grow()?;
            Ok(result)
        });
        self.depth -= 1;
        result
    }

    /// Reads a part whose height does not add to that of the parts before it.
    fn beside<T>(&mut self, inner: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let before = std::mem::take(&mut self.height);
        let result = inner(self);
        self.height = self.height.max(before);
        result
    }

    /// The tree read so far becomes a child of a new node, as in `a + b + c`.
    fn grow(&mut self) -> Result<()> {
        self.height += 1;
        match self.height <= MAX_DEPTH {
            true => Ok(()),
            false => Err(self.too_deep()),
        }
    }

    fn too_deep(&self) -> Error {
        let message = format!("The query is nested more than {MAX_DEPTH} levels deep.");
        Error::new(message, self.span()).suggest("Split it up with `WITH`.")
    }

    fn comma_list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let mut items = vec![item(self)?];
        while self.symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    /// Items up to a closing symbol, which is consumed. A comma may be last.
    fn list_until<T>(
        &mut self,
        close: &'static str,
        mut item: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut items = Vec::new();
        while !self.symbol(close) {
            items.push(item(self)?);
            if !self.symbol(",") && !self.is_symbol(close) {
                return Err(self.unexpected(&format!("`,` or `{close}`")));
            }
        }
        Ok(items)
    }

    // Names

    /// Any word, keywords included: used where only a name can stand.
    fn name(&mut self, what: &str) -> Result<String> {
        match self.peek() {
            Token::Word(name) | Token::Quoted(name) => {
                let name = name.clone();
                self.at += 1;
                Ok(name)
            }
            _ => Err(self.unexpected(what)),
        }
    }

    fn is_free_name(&self) -> bool {
        match self.peek() {
            Token::Quoted(_) => true,
            // `FROM a ANY LEFT JOIN b`
            Token::Word(word) if word.eq_ignore_ascii_case("ANY") => !["LEFT", "INNER", "JOIN"]
                .iter()
                .any(|join| self.is_word_at(1, join)),
            Token::Word(word) => !is_reserved(word),
            _ => false,
        }
    }

    /// `AS name`, or just a name that is not a keyword.
    fn alias(&mut self) -> Result<Option<String>> {
        if self.word("AS") {
            if let Token::String(name) = self.peek() {
                let name = name.clone();
                self.at += 1;
                return Ok(Some(name));
            }
            return self.name("a name").map(Some);
        }
        match self.is_free_name() {
            true => self.name("a name").map(Some),
            false => Ok(None),
        }
    }

    // Queries

    fn query(&mut self) -> Result<Query> {
        self.nested(|parser| {
            let start = parser.span();
            let with = match parser.word("WITH") {
                true => parser.ctes()?,
                false => vec![],
            };
            let mut query = parser.set_operand()?;
            // The names are visible in the whole query, so they go to its top.
            query = parser.set_operations(query)?;
            if !with.is_empty() {
                query.with.splice(0..0, with);
            }
            query.span = parser.since(start);
            Ok(query)
        })
    }

    fn ctes(&mut self) -> Result<Vec<Cte>> {
        if self.is_word("RECURSIVE") {
            return Err(self.unsupported(
                "`WITH RECURSIVE`",
                "Use `arrayJoin(range(n))` for a series.",
            ));
        }
        let ctes = self.comma_list(|parser| {
            let start = parser.span();
            let named = matches!(parser.peek(), Token::Word(_) | Token::Quoted(_))
                && parser.is_word_at(1, "AS")
                && parser.is_symbol_at(2, "(");
            let (name, value) = if named && parser.starts_query(3) {
                let name = parser.name("a name")?;
                parser.at += 2;
                let query = parser.query()?;
                parser.expect(")")?;
                (name, CteValue::Query(Box::new(query)))
            } else {
                let expr = parser.expr()?;
                parser.expect_word("AS")?;
                (parser.name("a name")?, CteValue::Expr(expr))
            };
            let span = parser.since(start);
            Ok(Cte { name, value, span })
        })?;
        Ok(ctes)
    }

    /// Whether a query begins `ahead` tokens from here, after any `(`.
    fn starts_query(&self, ahead: usize) -> bool {
        // Looks past a few parentheses only, to stay linear.
        let after = (ahead..ahead + 8).find(|&at| !self.is_symbol_at(at, "("));
        let word = |at, word| self.is_word_at(at, word);
        after.is_some_and(|at| word(at, "SELECT") || word(at, "WITH"))
    }

    /// `SELECT ...` or `( query )`. After `UNION`, it can have a `WITH` of its own.
    fn set_operand(&mut self) -> Result<Query> {
        if self.word("WITH") {
            let with = self.ctes()?;
            let mut query = self.nested(Self::set_operand)?;
            query.with.splice(0..0, with);
            return Ok(query);
        }
        if self.symbol("(") {
            let query = self.query()?;
            self.expect(")")?;
            return Ok(query);
        }
        self.select()
    }

    fn set_operator(&mut self) -> Result<Option<SetOp>> {
        let op = if self.word("UNION") {
            if self.word("ALL") {
                SetOp::UnionAll
            } else if self.word("DISTINCT") {
                SetOp::UnionDistinct
            } else {
                return Err(self
                    .unexpected("`ALL` or `DISTINCT` after `UNION`")
                    .suggest("Write `UNION ALL` to keep equal rows, or `UNION DISTINCT`."));
            }
        } else if self.word("INTERSECT") {
            SetOp::Intersect
        } else if self.word("EXCEPT") {
            SetOp::Except
        } else {
            return Ok(None);
        };
        if self.is_word("ALL") || self.is_word("DISTINCT") || self.is_word("BY") {
            return Err(self.unsupported("This form", "Write only `INTERSECT` or `EXCEPT`."));
        }
        Ok(Some(op))
    }

    /// Reads `UNION ...` after the first query, and the clauses of the whole.
    fn set_operations(&mut self, first: Query) -> Result<Query> {
        let start = first.span;
        let mut queries = vec![first];
        let mut used = None;
        loop {
            let at = self.span();
            let Some(op) = self.set_operator()? else {
                break;
            };
            if used.is_some_and(|other| other != op) {
                return Err(Error::new("Different set operations are mixed.", at)
                    .suggest("Put parentheses around one of them."));
            }
            used = Some(op);
            queries.push(self.set_operand()?);
        }
        let tail = ["ORDER", "LIMIT", "OFFSET"];
        let op = match used {
            Some(op) => op,
            // `(SELECT ...) LIMIT 1` is a union of one.
            None if tail.iter().any(|word| self.is_word(word)) => SetOp::UnionAll,
            None => return Ok(queries.remove(0)),
        };
        let mut query = Query {
            with: vec![],
            body: Body::Set { op, queries },
            order_by: vec![],
            limit_by: None,
            limit: None,
            offset: None,
            span: self.since(start),
        };
        // Only reached if the last part is in parentheses, or has none of these.
        self.tail(&mut query)?;
        Ok(query)
    }

    fn select(&mut self) -> Result<Query> {
        let start = self.span();
        if self.is_symbol("{") {
            return Err(self.unsupported(
                "A placeholder as a query",
                "Use placeholders inside a `SELECT`.",
            ));
        }
        if !self.word("SELECT") {
            return Err(self.unexpected("`SELECT`"));
        }
        let mut select = Select {
            distinct: self.word("DISTINCT"),
            ..Select::default()
        };
        if self.is_word("ON") && select.distinct {
            return Err(self.unsupported("`DISTINCT ON`", "Use `LIMIT 1 BY column`."));
        }
        if self.is_word("TOP") && matches!(self.peek_at(1), Token::Number(_)) {
            return Err(self.unsupported("`TOP`", "Use `LIMIT` at the end."));
        }
        loop {
            select.columns.push(self.column()?);
            // A comma may be last.
            if !self.symbol(",") || self.is_word("FROM") || *self.peek() == Token::End {
                break;
            }
        }
        if self.word("FROM") {
            select.from = Some(self.from()?);
        }
        select.array_join = self.array_join()?;
        let mut filters = Vec::new();
        if self.word("PREWHERE") {
            filters.push(self.expr()?);
        }
        if self.word("WHERE") {
            filters.push(self.expr()?);
        }
        select.filter = match filters.len() {
            2 => {
                let span = self.since(filters[0].span);
                let kind = ExprKind::And(filters);
                Some(Expr { kind, span })
            }
            _ => filters.pop(),
        };
        self.refuse_sample()?;
        if self.words(&["GROUP", "BY"]) {
            for (word, instead) in [
                ("ALL", "List the columns."),
                ("ROLLUP", "Join several queries with `UNION ALL`."),
                ("CUBE", "Join several queries with `UNION ALL`."),
                ("GROUPING", "Join several queries with `UNION ALL`."),
            ] {
                let call = word == "ALL" || self.is_symbol_at(1, "(") || self.is_word_at(1, "SETS");
                if self.is_word(word) && call {
                    return Err(self.unsupported(&format!("`GROUP BY {word}`"), instead));
                }
            }
            select.group_by = self.comma_list(Self::expr)?;
        }
        if self.is_word("WITH") {
            let instead = "Join a second query with `UNION ALL` for totals.";
            return Err(self.unsupported("`WITH TOTALS`, `ROLLUP` or `CUBE`", instead));
        }
        if self.word("HAVING") {
            select.having = Some(self.expr()?);
        }
        if self.word("WINDOW") {
            select.windows = self.comma_list(|parser| {
                let name = parser.name("a name for the window")?;
                parser.expect_word("AS")?;
                parser.expect("(")?;
                Ok((name, parser.window()?))
            })?;
        }
        if self.word("QUALIFY") {
            select.qualify = Some(self.expr()?);
        }
        let mut query = Query {
            with: vec![],
            body: Body::Select(Box::new(select)),
            order_by: vec![],
            limit_by: None,
            limit: None,
            offset: None,
            span: start,
        };
        self.tail(&mut query)?;
        query.span = self.since(start);
        Ok(query)
    }

    /// `ORDER BY`, `LIMIT ... BY`, `LIMIT` and `OFFSET`.
    fn tail(&mut self, query: &mut Query) -> Result<()> {
        if self.words(&["ORDER", "BY"]) {
            query.order_by = self.comma_list(Self::order_by_item)?;
        }
        while self.word("LIMIT") {
            let first = self.expr()?;
            let (limit, offset) = if self.symbol(",") {
                (self.expr()?, Some(first))
            } else if self.word("OFFSET") {
                (first, Some(self.expr()?))
            } else {
                (first, None)
            };
            if self.is_word("BY") && query.limit_by.is_none() {
                self.at += 1;
                let by = self.comma_list(Self::expr)?;
                query.limit_by = Some(LimitBy { limit, offset, by });
                continue;
            }
            query.limit = Some(limit);
            query.offset = offset;
            break;
        }
        if query.offset.is_none() && self.word("OFFSET") {
            query.offset = Some(self.expr()?);
        }
        for (word, instead) in [
            ("SETTINGS", "Settings are fixed for all queries."),
            ("FORMAT", "The result is always JSON."),
            ("INTO", "The result is always returned."),
        ] {
            if self.is_word(word) {
                return Err(self.unsupported(&format!("`{word}`"), instead));
            }
        }
        if self.is_word("WITH") {
            return Err(self.unsupported("`WITH TIES`", "Remove it."));
        }
        Ok(())
    }

    fn order_by_item(&mut self) -> Result<OrderBy> {
        let expr = self.expr()?;
        let descending = self.word("DESC") || self.word("DESCENDING");
        if !descending && !self.word("ASC") {
            self.word("ASCENDING");
        }
        let nulls_first = if self.words(&["NULLS", "FIRST"]) {
            Some(true)
        } else if self.words(&["NULLS", "LAST"]) {
            Some(false)
        } else {
            None
        };
        if self.is_word("WITH") && self.is_word_at(1, "FILL") {
            let instead = "Join with `arrayJoin(range(n))` to fill gaps.";
            return Err(self.unsupported("`WITH FILL`", instead));
        }
        if self.is_word("COLLATE") {
            return Err(self.unsupported("`COLLATE`", "Order by `lower(column)`."));
        }
        Ok(OrderBy {
            expr,
            descending,
            nulls_first,
        })
    }

    fn column(&mut self) -> Result<Column> {
        // `name: expression`
        let named = matches!(self.peek(), Token::Word(_) | Token::Quoted(_));
        if named && self.is_symbol_at(1, ":") {
            let alias = Some(self.name("a name")?);
            self.at += 1;
            let expr = self.expr()?;
            return Ok(Column { expr, alias });
        }
        let expr = self.expr()?;
        let alias = self.alias()?;
        Ok(Column { expr, alias })
    }

    // FROM

    fn from(&mut self) -> Result<From> {
        let table = self.table()?;
        let mut joins = Vec::new();
        while let Some(kind) = self.join_kind()? {
            let table = self.table()?;
            let on = if self.word("ON") {
                Some(JoinOn::Expr(self.expr()?))
            } else if self.word("USING") {
                let parens = self.symbol("(");
                let names = self.comma_list(|parser| parser.name("a column"))?;
                if parens {
                    self.expect(")")?;
                }
                Some(JoinOn::Using(names))
            } else {
                None
            };
            if on.is_none() != (kind == JoinKind::Cross) {
                return Err(match on {
                    None => self.unexpected("`ON`"),
                    Some(_) => Error::new("`CROSS JOIN` has no condition.", self.span())
                        .suggest("Use `JOIN`, or move the condition to `WHERE`."),
                });
            }
            joins.push(Join { kind, table, on });
        }
        Ok(From { table, joins })
    }

    fn join_kind(&mut self) -> Result<Option<JoinKind>> {
        if self.symbol(",") {
            return Ok(Some(JoinKind::Cross));
        }
        if self.is_word("ARRAY") || (self.is_word("LEFT") && self.is_word_at(1, "ARRAY")) {
            return Ok(None);
        }
        let start = self.span();
        let mut words: Vec<String> = Vec::new();
        let mut ahead = 0;
        // At most `GLOBAL ANY LEFT OUTER JOIN`.
        while ahead < 5 {
            match self.peek_at(ahead) {
                Token::Word(word) => words.push(word.to_ascii_uppercase()),
                _ => break,
            }
            ahead += 1;
            if words.last().is_some_and(|word| word == "JOIN") {
                break;
            }
        }
        if words.last().is_none_or(|word| word != "JOIN") {
            return Ok(None);
        }
        words.pop();
        // `LEFT ANY JOIN` is the same as `ANY LEFT JOIN`.
        words.retain(|word| word != "OUTER" && word != "ALL");
        words.sort_unstable();
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let kind = match words[..] {
            [] | ["INNER"] => JoinKind::Inner,
            ["LEFT"] => JoinKind::Left,
            ["RIGHT"] => JoinKind::Right,
            ["FULL"] => JoinKind::Full,
            ["CROSS"] => JoinKind::Cross,
            ["ANY", "LEFT"] => JoinKind::LeftAny,
            ["ANY"] | ["ANY", "INNER"] => JoinKind::InnerAny,
            ["LEFT", "SEMI"] | ["SEMI"] => JoinKind::LeftSemi,
            ["ANTI", "LEFT"] | ["ANTI"] => JoinKind::LeftAnti,
            ["ASOF", "LEFT"] => JoinKind::LeftAsof,
            ["ASOF"] | ["ASOF", "INNER"] => JoinKind::InnerAsof,
            _ => {
                let span = start.to(self.tokens[self.at + ahead - 1].span);
                return Err(Error::new("This kind of join is not supported.", span)
                    .suggest("Use `JOIN`, `LEFT JOIN`, `RIGHT JOIN` or `FULL JOIN`."));
            }
        };
        self.at += ahead;
        Ok(Some(kind))
    }

    fn table(&mut self) -> Result<TableRef> {
        let start = self.span();
        let source = if self.is_symbol("(") {
            if !self.starts_query(1) {
                return Err(self.unsupported("A join in parentheses", "Remove the parentheses."));
            }
            self.at += 1;
            let query = self.query()?;
            self.expect(")")?;
            TableSource::Query(Box::new(query))
        } else {
            let free = self.is_free_name();
            if !free {
                return Err(self.unexpected("a table or `(SELECT ...)`"));
            }
            let mut name = self.name("a table")?;
            while self.symbol(".") {
                name = format!("{name}.{}", self.name("a table")?);
            }
            if self.is_symbol("(") && name == "numbers" {
                self.at += 1;
                let args = self.comma_list(Self::expr)?;
                self.expect(")")?;
                numbers(args, self.since(start))?
            } else if self.is_symbol("(") {
                let span = self.since(start);
                let message = format!("Table functions such as `{name}()` are not supported.");
                return Err(Error::new(message, span)
                    .suggest("For a series of numbers, write `numbers(n)`."));
            } else {
                TableSource::Name(name)
            }
        };
        let span = self.since(start);
        // Duplicates are always left out, so this asks for nothing else.
        self.word("FINAL");
        let alias = self.alias()?;
        self.word("FINAL");
        self.refuse_sample()?;
        Ok(TableRef {
            source,
            alias,
            span,
        })
    }

    fn refuse_sample(&self) -> Result<()> {
        match self.is_word("SAMPLE") {
            true => Err(self.unsupported(
                "`SAMPLE`",
                "Filter on `cityHash64(distinct_id) % 10 = 0` instead.",
            )),
            false => Ok(()),
        }
    }

    fn array_join(&mut self) -> Result<Option<ArrayJoin>> {
        let left = self.is_word("LEFT") && self.is_word_at(1, "ARRAY");
        self.at += usize::from(left);
        if !self.words(&["ARRAY", "JOIN"]) {
            return Ok(None);
        }
        let columns = self.comma_list(Self::column)?;
        Ok(Some(ArrayJoin { left, columns }))
    }

    // Expressions

    fn expr(&mut self) -> Result<Expr> {
        self.nested(|parser| parser.binary(Level::Ternary))
    }

    /// Operators that bind at least as strongly as `min`.
    fn binary(&mut self, min: Level) -> Result<Expr> {
        let start = self.span();
        let mut left = self.prefix()?;
        while let Some(level) = self.operator_level() {
            if level < min {
                break;
            }
            left = self.operator(level, left)?;
            left.span = self.since(start);
            let flat = match &left.kind {
                ExprKind::And(list) | ExprKind::Or(list) => list.len() > 2,
                ExprKind::Call(call) => call.name == "concat" && call.args.len() > 2,
                _ => false,
            };
            if !flat {
                self.grow()?;
            }
        }
        Ok(left)
    }

    /// The right side of an operator.
    fn operand(&mut self, min: Level) -> Result<Expr> {
        self.beside(|parser| parser.binary(min))
    }

    /// The operator at this place, if there is one.
    fn operator_level(&self) -> Option<Level> {
        Some(match self.peek() {
            Token::Symbol(symbol) => match *symbol {
                "?" => Level::Ternary,
                "??" => Level::Nullish,
                "=" | "==" | "!=" | "<>" | "<" | "<=" | ">" | ">=" | "~" | "=~" | "!~" | "~*"
                | "=~*" | "!~*" => Level::Compare,
                "+" | "-" | "||" => Level::Add,
                "*" | "/" | "%" => Level::Multiply,
                _ => return None,
            },
            Token::Word(word) => {
                let word = word.to_ascii_uppercase();
                let next = |word| self.is_word_at(1, word);
                match word.as_str() {
                    "OR" => Level::Or,
                    "AND" => Level::And,
                    "BETWEEN" => Level::Between,
                    "NOT" if next("BETWEEN") => Level::Between,
                    "NOT" if next("IN") || next("LIKE") || next("ILIKE") => Level::Compare,
                    "GLOBAL" if next("IN") || next("NOT") => Level::Compare,
                    "IN" | "LIKE" | "ILIKE" => Level::Compare,
                    "IS" => Level::Is,
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn operator(&mut self, level: Level, left: Expr) -> Result<Expr> {
        let kind = match level {
            Level::Ternary => {
                self.at += 1;
                let then = self.expr()?;
                self.expect(":")?;
                let otherwise = self.expr()?;
                call("if", vec![left, then, otherwise])
            }
            Level::Or | Level::And => {
                self.at += 1;
                let right = self.operand(match level {
                    Level::Or => Level::And,
                    _ => Level::Not,
                })?;
                let mut list = match (level, left.kind) {
                    (Level::Or, ExprKind::Or(list)) | (Level::And, ExprKind::And(list)) => list,
                    (_, kind) => vec![Expr {
                        kind,
                        span: left.span,
                    }],
                };
                list.push(right);
                match level {
                    Level::Or => ExprKind::Or(list),
                    _ => ExprKind::And(list),
                }
            }
            Level::Between => {
                let negated = self.word("NOT");
                self.at += 1;
                let low = Box::new(self.operand(Level::Nullish)?);
                self.expect_word("AND")?;
                let high = Box::new(self.operand(Level::Nullish)?);
                ExprKind::Between {
                    expr: Box::new(left),
                    low,
                    high,
                    negated,
                }
            }
            Level::Nullish => {
                self.at += 1;
                let right = self.operand(Level::Is)?;
                call("ifNull", vec![left, right])
            }
            Level::Is => {
                self.at += 1;
                let negated = self.word("NOT");
                if self.is_word("DISTINCT") {
                    return Err(self.unsupported(
                        "`IS DISTINCT FROM`",
                        "Use `=` or `!=`: they also compare NULL.",
                    ));
                }
                if !self.word("NULL") {
                    return Err(self.unexpected("`NULL`"));
                }
                let name = if negated { "isNotNull" } else { "isNull" };
                call(name, vec![left])
            }
            Level::Compare => {
                let op = self.compare_op()?;
                let right = self.operand(Level::Add)?;
                ExprKind::Compare {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                }
            }
            Level::Add if self.symbol("||") => {
                let right = self.operand(Level::Multiply)?;
                match left.kind {
                    ExprKind::Call(mut call) if call.name == "concat" => {
                        call.args.push(right);
                        ExprKind::Call(call)
                    }
                    kind => {
                        let span = left.span;
                        call("concat", vec![Expr { kind, span }, right])
                    }
                }
            }
            Level::Add | Level::Multiply => {
                let op = match self.advance() {
                    Token::Symbol("+") => ArithmeticOp::Add,
                    Token::Symbol("-") => ArithmeticOp::Sub,
                    Token::Symbol("*") => ArithmeticOp::Mul,
                    Token::Symbol("/") => ArithmeticOp::Div,
                    _ => ArithmeticOp::Mod,
                };
                let right = self.operand(match level {
                    Level::Add => Level::Multiply,
                    _ => Level::Unary,
                })?;
                ExprKind::Arithmetic {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                }
            }
            // Never returned by `operator_level`.
            Level::Not | Level::Unary => return Err(self.unexpected("an operator")),
        };
        Ok(kind.into())
    }

    fn compare_op(&mut self) -> Result<CompareOp> {
        self.word("GLOBAL");
        let negated = self.word("NOT");
        let pick = |yes, no| if negated { no } else { yes };
        Ok(match self.advance() {
            Token::Symbol("=" | "==") => CompareOp::Eq,
            Token::Symbol("!=" | "<>") => CompareOp::NotEq,
            Token::Symbol("<") => CompareOp::Lt,
            Token::Symbol("<=") => CompareOp::LtEq,
            Token::Symbol(">") => CompareOp::Gt,
            Token::Symbol(">=") => CompareOp::GtEq,
            Token::Symbol("~" | "=~") => CompareOp::Regex,
            Token::Symbol("!~") => CompareOp::NotRegex,
            Token::Symbol("~*" | "=~*") => CompareOp::IRegex,
            Token::Symbol("!~*") => CompareOp::NotIRegex,
            Token::Word(word) if word.eq_ignore_ascii_case("LIKE") => {
                pick(CompareOp::Like, CompareOp::NotLike)
            }
            Token::Word(word) if word.eq_ignore_ascii_case("ILIKE") => {
                pick(CompareOp::ILike, CompareOp::NotILike)
            }
            Token::Word(word) if word.eq_ignore_ascii_case("IN") => {
                let named = matches!(self.peek_at(1), Token::Number(_) | Token::String(_));
                match named && self.word("COHORT") {
                    true => pick(CompareOp::InCohort, CompareOp::NotInCohort),
                    false => pick(CompareOp::In, CompareOp::NotIn),
                }
            }
            _ => {
                self.at -= 1;
                return Err(self.unexpected("a comparison"));
            }
        })
    }

    fn prefix(&mut self) -> Result<Expr> {
        let start = self.span();
        // `NOT (a) = b` is `not(a) = b`, as in PostHog.
        if self.is_word("NOT") && !self.is_symbol_at(1, "(") {
            self.at += 1;
            let inner = self.nested(|parser| parser.binary(Level::Between))?;
            let kind = ExprKind::Not(Box::new(inner));
            let span = self.since(start);
            return Ok(Expr { kind, span });
        }
        if self.symbol("-") {
            let inner = self.nested(Self::prefix)?;
            let kind = match inner.kind {
                ExprKind::Constant(Constant::Int(n)) => ExprKind::Constant(Constant::Int(-n)),
                ExprKind::Constant(Constant::Float(n)) => ExprKind::Constant(Constant::Float(-n)),
                _ => call("negate", vec![inner]),
            };
            let span = self.since(start);
            return Ok(Expr { kind, span });
        }
        if self.symbol("+") {
            return self.nested(Self::prefix);
        }
        let mut expr = self.primary()?;
        loop {
            // `* . 1` would be written as `*.1`, which is something else.
            let has_more = [".", "?.", "[", "::"]
                .iter()
                .any(|next| self.is_symbol(next));
            if matches!(expr.kind, ExprKind::Asterisk { .. }) && has_more {
                return Err(self.unexpected("the end of the column after `*`"));
            }
            let kind = if self.symbol(".") || self.symbol("?.") {
                match self.advance() {
                    // `properties?.['a']`
                    Token::Symbol("[") => {
                        self.at -= 1;
                        continue;
                    }
                    Token::Word(key) | Token::Quoted(key) => match expr.kind {
                        ExprKind::Field(mut parts) => {
                            parts.push(key);
                            ExprKind::Field(parts)
                        }
                        kind => {
                            let span = expr.span;
                            let base = Box::new(Expr { kind, span });
                            ExprKind::Access { base, key }
                        }
                    },
                    Token::Number(key) => ExprKind::Access {
                        base: Box::new(expr),
                        key,
                    },
                    Token::Symbol("*") => match expr.kind {
                        ExprKind::Field(mut parts) if parts.len() == 1 => {
                            ExprKind::Asterisk { table: parts.pop() }
                        }
                        _ => {
                            return Err(Error::new(
                                "`*` works only on a table.",
                                self.since(start),
                            ));
                        }
                    },
                    Token::End => return Err(self.unexpected("a name after `.`")),
                    _ => {
                        self.at -= 1;
                        return Err(self.unexpected("a name after `.`"));
                    }
                }
            } else if self.symbol("[") {
                if self.is_symbol(":") {
                    return Err(
                        self.unsupported("A slice", "Use `arraySlice(array, from, length)`.")
                    );
                }
                let index = Box::new(self.expr()?);
                if self.is_symbol(":") {
                    return Err(
                        self.unsupported("A slice", "Use `arraySlice(array, from, length)`.")
                    );
                }
                self.expect("]")?;
                ExprKind::Index {
                    base: Box::new(expr),
                    index,
                }
            } else if self.symbol("::") {
                let to = self.type_name()?;
                ExprKind::Cast {
                    expr: Box::new(expr),
                    to,
                }
            } else {
                return Ok(expr);
            };
            if !matches!(kind, ExprKind::Field(_)) {
                self.grow()?;
            }
            let span = self.since(start);
            expr = Expr { kind, span };
        }
    }

    fn type_name(&mut self) -> Result<String> {
        let name = self.name("a type")?;
        if self.is_symbol("(") {
            return Err(self.unsupported(
                "A type with parameters",
                "Use a plain type such as `Int`, `Float`, `String`, `Date` or `DateTime`.",
            ));
        }
        Ok(name)
    }

    fn primary(&mut self) -> Result<Expr> {
        let start = self.span();
        let kind = match self.peek().clone() {
            Token::Number(text) => {
                self.at += 1;
                ExprKind::Constant(number(&text, start)?)
            }
            Token::String(text) => {
                self.at += 1;
                ExprKind::Constant(Constant::String(text))
            }
            Token::Symbol("(") => return self.parenthesis(),
            Token::Symbol("[") => {
                self.at += 1;
                ExprKind::Array(self.list_until("]", Self::expr)?)
            }
            Token::Symbol("{") => self.placeholder()?,
            Token::Symbol("*") => {
                self.at += 1;
                ExprKind::Asterisk { table: None }
            }
            Token::Symbol("<") => self.nested(Self::tag)?,
            Token::Quoted(name) => {
                self.at += 1;
                if self.symbol("->") {
                    self.lambda(vec![name])?
                } else {
                    ExprKind::Field(vec![name])
                }
            }
            Token::Word(word) => self.word_expr(word)?,
            Token::Symbol(_) | Token::End => return Err(self.unexpected("an expression")),
        };
        let span = self.since(start);
        Ok(Expr { kind, span })
    }

    /// `properties.plan AS 'plan'`: the name as a text, and the expression.
    fn binding(&mut self) -> Result<Vec<Expr>> {
        let value = self.expr()?;
        self.expect_word("AS")?;
        let span = self.span();
        let name = match self.peek().clone() {
            Token::String(name) => {
                self.at += 1;
                name
            }
            _ => self.name("a name")?,
        };
        let kind = ExprKind::Constant(Constant::String(name));
        Ok(vec![Expr { kind, span }, value])
    }

    /// `{a.b}`
    fn placeholder(&mut self) -> Result<ExprKind> {
        self.at += 1;
        let mut path = vec![self.name("the name of a placeholder")?];
        while self.symbol(".") {
            path.push(self.name("a name after `.`")?);
        }
        if (path == ["filters"] || path == ["filters", "previous"]) && self.symbol("(") {
            return self.bound_filters(&path.join("."));
        }
        if path == ["filters", "breakdown"] || path == ["filters", "interval"] {
            let is_breakdown = path[1] == "breakdown";
            if self.symbol("(") {
                let args = match is_breakdown {
                    true => self.list_until(")", Self::binding)?.concat(),
                    false => self.list_until(")", Self::expr)?,
                };
                self.expect("}")?;
                // No function can have such a name, so only the code that knows the
                // filters can put something in its place.
                return Ok(ExprKind::Call(Call {
                    name: format!("{{{}}}", path.join(".")),
                    args,
                    ..Call::default()
                }));
            }
            if is_breakdown {
                return Err(self.unsupported(
                    "`{filters.breakdown}` without columns",
                    "Write `{filters.breakdown(properties.plan AS 'plan')}`.",
                ));
            }
        }
        if self.is_symbol("(") || self.is_symbol(":") {
            let instead = "Use a name such as `{filters}` or `{variables.country}`, or \
                           `{filters(my_column AS timestamp)}`.";
            return Err(self.unsupported("This placeholder", instead));
        }
        self.expect("}")?;
        Ok(ExprKind::Placeholder(path))
    }

    /// The rest of `{filters(joined AS timestamp, plan AS 'plan')}`: what the filters are
    /// about in this query, by their keys. The compiler puts the condition in its place.
    fn bound_filters(&mut self, path: &str) -> Result<ExprKind> {
        let start = self.span();
        let pairs = self.list_until(")", Self::binding)?;
        let mut keys = HashSet::new();
        for pair in &pairs {
            let Some(name) = pair.first() else { continue };
            if let ExprKind::Constant(Constant::String(key)) = &name.kind
                && !keys.insert(key.as_str())
            {
                let message = format!("`{{{path}(...)}}` has `{key}` more than once.");
                return Err(Error::new(message, name.span));
            }
        }
        if pairs.is_empty() {
            let message = format!("`{{{path}(...)}}` needs a column.");
            let instead = format!("Write `{{{path}(my_column AS timestamp)}}`.");
            return Err(Error::new(message, start).suggest(instead));
        }
        self.expect("}")?;
        Ok(call(&format!("{{{path}}}"), pairs.concat()))
    }

    /// `(query)`, `(expr)`, `(a, b)` or `(a, b) -> expr`.
    fn parenthesis(&mut self) -> Result<Expr> {
        let start = self.span();
        if let Some(params) = self.lambda_params() {
            let kind = self.lambda(params)?;
            let span = self.since(start);
            return Ok(Expr { kind, span });
        }
        self.at += 1;
        if self.is_word("SELECT") || (self.is_word("WITH") && !self.is_symbol_at(1, "(")) {
            let query = self.query()?;
            self.expect(")")?;
            let kind = ExprKind::Subquery(Box::new(query));
            let span = self.since(start);
            return Ok(Expr { kind, span });
        }
        let first = self.expr()?;
        // `((SELECT 1) UNION ALL (SELECT 2))`: only now it is known to be a query.
        let set = ["UNION", "INTERSECT", "EXCEPT"];
        if set.iter().any(|word| self.is_word(word)) {
            let ExprKind::Subquery(query) = first.kind else {
                return Err(self.unexpected("`)`"));
            };
            let query = self.set_operations(*query)?;
            self.expect(")")?;
            let kind = ExprKind::Subquery(Box::new(query));
            let span = self.since(start);
            return Ok(Expr { kind, span });
        }
        if self.symbol(")") {
            return Ok(first);
        }
        if !self.symbol(",") {
            return Err(self.unexpected("`,` or `)`"));
        }
        let mut items = vec![first];
        items.extend(self.list_until(")", Self::expr)?);
        let kind = ExprKind::Tuple(items);
        let span = self.since(start);
        Ok(Expr { kind, span })
    }

    /// Reads `(a, b) ->`, or nothing.
    fn lambda_params(&mut self) -> Option<Vec<String>> {
        let mut ahead = 1;
        let mut params = Vec::new();
        while let Token::Word(name) | Token::Quoted(name) = self.peek_at(ahead) {
            params.push(name.clone());
            ahead += 1;
            if !self.is_symbol_at(ahead, ",") {
                break;
            }
            ahead += 1;
        }
        if !self.is_symbol_at(ahead, ")") || !self.is_symbol_at(ahead + 1, "->") {
            return None;
        }
        self.at += ahead + 2;
        Some(params)
    }

    fn lambda(&mut self, params: Vec<String>) -> Result<ExprKind> {
        let body = Box::new(self.expr()?);
        Ok(ExprKind::Lambda { params, body })
    }

    /// An expression that begins with a word.
    /// `<a href={properties.$current_url}>Open</a>`. As in PostHog, it becomes a list with
    /// the names and values, which the web app draws: `('__hx_tag', 'a', 'href', ...)`.
    fn tag(&mut self) -> Result<ExprKind> {
        let opened = self.span();
        self.expect("<")?;
        let name = self.name("the name of a tag")?;
        let mut parts: Vec<Expr> = vec!["__hx_tag".into(), name.as_str().into()];
        while !self.symbol(">") {
            if self.symbol("/") {
                self.expect(">")?;
                return Ok(ExprKind::Tuple(parts));
            }
            let attribute = self.name("an attribute, `>` or `/>`");
            parts.push(attribute.map_err(|error| error.suggest(GAP))?.into());
            parts.push(match self.symbol("=") {
                false => true.into(),
                true => match self.peek().clone() {
                    Token::String(text) | Token::Quoted(text) => {
                        self.at += 1;
                        text.into()
                    }
                    _ => self.braces()?,
                },
            });
        }
        let mut children = vec![];
        loop {
            children.extend(self.tag_text().map(Expr::from));
            if self.is_symbol("<") && self.is_symbol_at(1, "/") {
                self.at += 2;
                if self.name("the name of the tag")? != name {
                    self.at -= 1;
                    return Err(self.unexpected(&format!("`{name}`")));
                }
                self.expect(">")?;
                break;
            }
            children.push(match self.peek() {
                Token::Symbol("<") => {
                    let start = self.span();
                    let kind = self.nested(Self::tag)?;
                    let span = self.since(start);
                    Expr { kind, span }
                }
                Token::Symbol("{") => self.braces()?,
                _ => {
                    let message = format!("The tag `<{name}>` is not closed.");
                    return Err(Error::new(message, opened).suggest(GAP));
                }
            });
        }
        if !children.is_empty() {
            parts.push("children".into());
            parts.push(ExprKind::Tuple(children).into());
        }
        Ok(ExprKind::Tuple(parts))
    }

    fn braces(&mut self) -> Result<Expr> {
        self.expect("{")?;
        let expr = self.expr()?;
        self.expect("}")?;
        Ok(expr)
    }

    /// The text between two tags as it was written. `None` if it only breaks the line.
    fn tag_text(&mut self) -> Option<String> {
        let start = self.tokens[self.at.saturating_sub(1)].span.end;
        while !matches!(self.peek(), Token::Symbol("<" | "{") | Token::End) {
            self.advance();
        }
        let text = self.text.get(start..self.span().start).unwrap_or_default();
        let is_break = text.contains('\n') && text.trim().is_empty();
        (!text.is_empty() && !is_break).then(|| text.to_owned())
    }

    /// `f'https://example.com/{properties.id}'`
    fn template(&mut self) -> Result<ExprKind> {
        self.at += 1;
        let span = self.span();
        let Token::String(text) = self.advance() else {
            return Err(self.unexpected("a string"));
        };
        let mut parts: Vec<Expr> = vec![];
        let mut rest = text.as_str();
        while let Some(start) = rest.find('{') {
            let end = rest[start..].find('}').map(|end| start + end);
            let end = end.ok_or_else(|| {
                Error::new("A `{` in this text is not closed.", span).suggest("Add `}`.")
            })?;
            if start > 0 {
                parts.push(rest[..start].into());
            }
            let mut part =
                parse_expr(&rest[start + 1..end]).map_err(|error| Error { span, ..error })?;
            part.visit_mut(&mut |expr| {
                expr.span = span;
                Ok(())
            })?;
            parts.push(part);
            rest = &rest[end + 1..];
        }
        parts.push(rest.into());
        Ok(call("concat", parts))
    }

    fn word_expr(&mut self, word: String) -> Result<ExprKind> {
        let start = self.span();
        let call_next = self.is_symbol_at(1, "(");
        let string_next = matches!(self.peek_at(1), Token::String(_));
        match word.to_ascii_uppercase().as_str() {
            "F" if string_next => return self.template(),
            "NULL" => {
                self.at += 1;
                return Ok(ExprKind::Constant(Constant::Null));
            }
            "TRUE" | "FALSE" if !call_next => {
                self.at += 1;
                let value = word.eq_ignore_ascii_case("true");
                return Ok(ExprKind::Constant(Constant::Bool(value)));
            }
            "CASE" => return self.case(),
            "CAST" if call_next => {
                self.at += 2;
                let expr = Box::new(self.expr()?);
                if self.is_symbol(",") {
                    return Err(self
                        .unexpected("`AS`")
                        .suggest("Write `CAST(value AS type)`."));
                }
                self.expect_word("AS")?;
                let to = self.type_name()?;
                self.expect(")")?;
                return Ok(ExprKind::Cast { expr, to });
            }
            "INTERVAL" => return self.interval(),
            "DATE" | "TIMESTAMP" if string_next => {
                self.at += 1;
                let value = self.primary()?;
                let name = match word.to_ascii_uppercase().as_str() {
                    "DATE" => "toDate",
                    _ => "toDateTime",
                };
                return Ok(call(name, vec![value]));
            }
            "ARRAY" if self.is_symbol_at(1, "[") => {
                self.at += 2;
                return Ok(ExprKind::Array(self.list_until("]", Self::expr)?));
            }
            "F" if string_next => {
                return Err(self.unsupported("A template string", "Join strings with `||`."));
            }
            _ => {}
        }
        if self.is_symbol_at(1, "->") {
            self.at += 2;
            return self.lambda(vec![word]);
        }
        if call_next {
            self.at += 1;
            return self.call(word, start);
        }
        if is_reserved(&word) {
            return Err(self.unexpected("an expression"));
        }
        self.at += 1;
        Ok(ExprKind::Field(vec![word]))
    }

    fn case(&mut self) -> Result<ExprKind> {
        self.at += 1;
        let operand = match self.is_word("WHEN") {
            true => None,
            false => Some(Box::new(self.expr()?)),
        };
        let mut branches = Vec::new();
        while self.word("WHEN") {
            let condition = self.expr()?;
            self.expect_word("THEN")?;
            branches.push((condition, self.expr()?));
        }
        if branches.is_empty() {
            return Err(self.unexpected("`WHEN`"));
        }
        let otherwise = match self.word("ELSE") {
            true => Some(Box::new(self.expr()?)),
            false => None,
        };
        self.expect_word("END")?;
        Ok(ExprKind::Case {
            operand,
            branches,
            otherwise,
        })
    }

    /// `INTERVAL 7 DAY` or `INTERVAL '7 days'`
    fn interval(&mut self) -> Result<ExprKind> {
        self.at += 1;
        let at = self.span();
        if let Token::String(text) = self.peek() {
            let mut parts = text.split_whitespace();
            let number = parts.next().and_then(|part| part.parse().ok());
            let unit = parts.next().and_then(IntervalUnit::parse);
            if let (Some(number), Some(unit), None) = (number, unit, parts.next()) {
                self.at += 1;
                let kind = ExprKind::Constant(Constant::Int(number));
                let value = Box::new(Expr { kind, span: at });
                return Ok(ExprKind::Interval { value, unit });
            }
            return Err(
                Error::new("This interval cannot be read.", at).suggest("Write `INTERVAL 7 DAY`.")
            );
        }
        let value = Box::new(self.nested(|parser| parser.binary(Level::Add))?);
        let unit = match self.peek() {
            Token::Word(word) => IntervalUnit::parse(word),
            _ => None,
        };
        let Some(unit) = unit else {
            return Err(self.unexpected("a unit such as `DAY` or `HOUR`"));
        };
        self.at += 1;
        Ok(ExprKind::Interval { value, unit })
    }

    /// Arguments and what may follow them. The name has been read.
    fn call(&mut self, name: String, start: Span) -> Result<ExprKind> {
        self.expect("(")?;
        let mut call = Call {
            name,
            ..Call::default()
        };
        call.distinct = self.word("DISTINCT");
        call.args = self.args()?;
        if self.is_symbol("(") {
            if call.distinct {
                return Err(self.unexpected("no second list of arguments"));
            }
            self.at += 1;
            call.params = Some(std::mem::take(&mut call.args));
            call.distinct = self.word("DISTINCT");
            call.args = self.args()?;
        }
        if self.is_word("WITHIN") {
            return Err(self.unsupported("`WITHIN GROUP`", "Use `quantile(0.5)(value)`."));
        }
        if self.is_word("IGNORE") || self.is_word("RESPECT") {
            return Err(self.unsupported(
                "`IGNORE NULLS`",
                "Filter with `If`, as in `anyIf(x, x IS NOT NULL)`.",
            ));
        }
        if self.is_word("FILTER") && self.is_symbol_at(1, "(") {
            self.at += 2;
            self.expect_word("WHERE")?;
            call.filter = Some(Box::new(self.expr()?));
            self.expect(")")?;
        }
        if self.word("OVER") {
            call.over = Some(if self.symbol("(") {
                Over::Window(self.window()?)
            } else {
                Over::Named(self.name("`(` or the name of a window")?)
            });
        }
        if call.name.eq_ignore_ascii_case("not") && call.args.len() == 1 && call.over.is_none() {
            let arg = call.args.remove(0);
            return Ok(ExprKind::Not(Box::new(arg)));
        }
        if call.args.is_empty() && call.distinct {
            return Err(Error::new(
                "`DISTINCT` needs an argument.",
                self.since(start),
            ));
        }
        Ok(ExprKind::Call(call))
    }

    fn args(&mut self) -> Result<Vec<Expr>> {
        // `f(SELECT ...)`
        if self.is_word("SELECT") {
            let start = self.span();
            let query = self.query()?;
            self.expect(")")?;
            let kind = ExprKind::Subquery(Box::new(query));
            let span = self.since(start);
            return Ok(vec![Expr { kind, span }]);
        }
        let args = self.list_until(")", |parser| {
            let arg = parser.expr()?;
            if parser.is_word("AS") {
                let instead = "Name columns only in the list after `SELECT`.";
                return Err(parser.unsupported("A name inside an expression", instead));
            }
            if parser.is_word("ORDER") {
                let instead = "Use `arraySort(groupArray(x))`.";
                return Err(parser.unsupported("`ORDER BY` inside a function", instead));
            }
            Ok(arg)
        })?;
        Ok(args)
    }

    /// The inside of `OVER (...)`, with the closing `)`.
    fn window(&mut self) -> Result<Window> {
        let mut window = Window::default();
        if self.words(&["PARTITION", "BY"]) {
            window.partition_by = self.comma_list(Self::expr)?;
        }
        if self.words(&["ORDER", "BY"]) {
            window.order_by = self.comma_list(Self::order_by_item)?;
        }
        let unit = if self.word("ROWS") {
            Some(FrameUnit::Rows)
        } else if self.word("RANGE") {
            Some(FrameUnit::Range)
        } else {
            None
        };
        if let Some(unit) = unit {
            let between = self.word("BETWEEN");
            let start = self.frame_bound()?;
            let end = match between {
                true => {
                    self.expect_word("AND")?;
                    Some(self.frame_bound()?)
                }
                false => None,
            };
            window.frame = Some(Frame { unit, start, end });
        }
        self.expect(")")?;
        Ok(window)
    }

    fn frame_bound(&mut self) -> Result<FrameBound> {
        if self.words(&["CURRENT", "ROW"]) {
            return Ok(FrameBound::CurrentRow);
        }
        if self.words(&["UNBOUNDED", "PRECEDING"]) {
            return Ok(FrameBound::UnboundedPreceding);
        }
        if self.words(&["UNBOUNDED", "FOLLOWING"]) {
            return Ok(FrameBound::UnboundedFollowing);
        }
        let rows = match self.peek() {
            Token::Number(text) => text.parse::<u32>().ok(),
            _ => None,
        };
        let Some(rows) = rows else {
            return Err(self.unexpected("a number of rows, `UNBOUNDED` or `CURRENT ROW`"));
        };
        self.at += 1;
        if self.word("PRECEDING") {
            Ok(FrameBound::Preceding(rows))
        } else if self.word("FOLLOWING") {
            Ok(FrameBound::Following(rows))
        } else {
            Err(self.unexpected("`PRECEDING` or `FOLLOWING`"))
        }
    }
}

impl IntervalUnit {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Second, "SECOND"),
        (Self::Minute, "MINUTE"),
        (Self::Hour, "HOUR"),
        (Self::Day, "DAY"),
        (Self::Week, "WEEK"),
        (Self::Month, "MONTH"),
        (Self::Quarter, "QUARTER"),
        (Self::Year, "YEAR"),
    ];

    /// `day`, `DAY` or `days`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.to_ascii_uppercase();
        let text = text.strip_suffix('S').unwrap_or(&text);
        let mut all = Self::ALL.into_iter();
        all.find(|(_, name)| *name == text).map(|(unit, _)| unit)
    }

    pub fn name(self) -> &'static str {
        let mut all = Self::ALL.into_iter();
        all.find(|(unit, _)| *unit == self)
            .map_or("DAY", |(_, name)| name)
    }
}

fn call(name: &str, args: Vec<Expr>) -> ExprKind {
    ExprKind::Call(Call {
        name: name.to_owned(),
        args,
        ..Call::default()
    })
}

fn number(text: &str, span: Span) -> Result<Constant> {
    let int = match text.strip_prefix("0x").or(text.strip_prefix("0X")) {
        Some(hex) => i64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    };
    if let Some(int) = int {
        return Ok(Constant::Int(int));
    }
    let float = text.parse::<f64>().ok().filter(|float| float.is_finite());
    let too_large = || {
        Error::new(
            format!("`{}` is too large for a number.", short(text)),
            span,
        )
    };
    float.map(Constant::Float).ok_or_else(too_large)
}

/// The start of a text, for messages.
fn short(text: &str) -> String {
    match text.char_indices().nth(40) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}
