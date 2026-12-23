//! Help for the SQL editor: errors without running, and suggestions.

use app_core::error::ApiError;
use app_core::ids::ProjectId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::engine::{HogQlQuery, QueryError, Target, read};
use crate::hogql::ast::{Expr, ExprKind};
use crate::hogql::lexer::{Spanned, Token, tokenize_lenient};
use crate::hogql::schema::{TABLES, View, group_index, table};
use crate::hogql::types::Type;
use crate::hogql::{self, Options, Span, build, compile, functions, parse_expr, parse_query};
use crate::work::aside;

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct ValidateRequest {
    /// The HogQL text.
    query: String,
    /// The text is one expression about events, not a whole query.
    #[serde(default)]
    expression: bool,
    /// As in a `HogQLQuery`.
    #[serde(default)]
    filters: Option<Value>,
    #[serde(default)]
    variables: Option<Value>,
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Validation {
    valid: bool,
    /// The first thing that is wrong.
    errors: Vec<Problem>,
    /// Names of the columns of the result.
    columns: Vec<String>,
}

#[derive(Debug, Serialize, ToSchema)]
struct Problem {
    message: String,
    suggestion: Option<String>,
    /// Position in UTF-16 units, as JavaScript counts. Both 0: the whole text.
    start: usize,
    end: usize,
}

fn to_utf16(text: &str, at: usize) -> usize {
    let before = text.get(..at).unwrap_or(text);
    before.encode_utf16().count()
}

fn from_utf16(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (index, c) in text.char_indices() {
        if units >= at {
            return index;
        }
        units += c.len_utf16();
    }
    text.len()
}

pub(crate) async fn node_of(
    request: &ValidateRequest,
    target: &Target,
    postgres: &sqlx::PgPool,
) -> Result<HogQlQuery, ApiError> {
    let text = &request.query;
    let node = serde_json::json!({
        "query": text, "filters": request.filters, "variables": request.variables,
    });
    let mut node: HogQlQuery = read("query", &node)?;
    node.look_up(postgres, target).await?;
    Ok(node)
}

pub(crate) fn validate(
    request: &ValidateRequest,
    node: &HogQlQuery,
    target: &Target,
) -> Validation {
    let text = &request.query;
    let check = || {
        let mut query = match request.expression {
            true => build::select([parse_expr(text)?]).from("events").build(),
            false => parse_query(text)?,
        };
        let filters = Some(node.prepare(&mut query, target)?);
        let options = Options {
            filters,
            ..Options::default()
        };
        compile(&query, &target.environment, &options)
    };
    match check() {
        Ok(compiled) => Validation {
            valid: true,
            errors: vec![],
            columns: compiled.columns,
        },
        Err(error) => {
            let hogql::Error {
                message,
                span,
                suggestion,
            } = error;
            let (start, end) = (to_utf16(text, span.start), to_utf16(text, span.end));
            Validation {
                valid: false,
                errors: vec![Problem {
                    message,
                    suggestion,
                    start,
                    end,
                }],
                columns: vec![],
            }
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct SchemaTable {
    name: &'static str,
    about: &'static str,
    columns: Vec<SchemaColumn>,
    /// Other tables that can be reached with a dot, such as `person.properties`.
    joins: Vec<SchemaJoin>,
}

#[derive(Debug, Serialize, ToSchema)]
struct SchemaColumn {
    name: &'static str,
    #[serde(rename = "type")]
    kind: &'static str,
    about: &'static str,
}

#[derive(Debug, Serialize, ToSchema)]
struct SchemaJoin {
    name: String,
    /// Name of the table.
    table: &'static str,
    /// The `index` of the type of group, for joins to `groups`.
    group_type_index: Option<u8>,
}

/// Everything that `FROM` can name.
pub(crate) fn schema(group_types: &[(String, u8)]) -> Vec<SchemaTable> {
    let join = |name: &str, table, group_type_index| SchemaJoin {
        name: name.to_owned(),
        table,
        group_type_index,
    };
    let tables = TABLES.iter().map(|(name, view, about)| {
        let mut joins = vec![];
        if *view == View::Events {
            joins.push(join("person", "persons", None));
            joins.push(join("session", "sessions", None));
            let groups = group_types.iter();
            joins.extend(groups.map(|(name, index)| join(name, "groups", Some(*index))));
        }
        let columns = view.columns().iter().map(|column| SchemaColumn {
            name: column.name,
            kind: Type::new(column.base).name(),
            about: column.about,
        });
        SchemaTable {
            name,
            about,
            columns: columns.collect(),
            joins,
        }
    });
    tables.collect()
}

#[derive(Debug, Deserialize, ToSchema)]
pub(crate) struct AutocompleteRequest {
    query: String,
    /// Place of the cursor, in UTF-16 units.
    position: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub(crate) struct Suggestion {
    label: String,
    /// What to write instead of the text between `start` and `end`.
    insert: String,
    kind: SuggestionKind,
    detail: String,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SuggestionKind {
    Table,
    Column,
    Property,
    Function,
    Event,
    Keyword,
}

const MAX_SUGGESTIONS: usize = 100;
const KEYWORDS: &str = "SELECT FROM WHERE GROUP BY ORDER BY LIMIT HAVING JOIN LEFT JOIN WITH AS AND \
    OR NOT IN IS NULL BETWEEN LIKE ILIKE CASE WHEN THEN ELSE END DISTINCT UNION ALL INTERVAL";

/// What the text before the cursor asks for.
#[derive(Debug, PartialEq)]
enum Place {
    Table,
    /// After `a.b.`, or without a chain.
    Field(Vec<String>),
    EventName,
    /// Inside other text, or after a number.
    Nothing,
}

/// The place, and the part of the text that a suggestion replaces.
fn place(text: &str, cursor: usize) -> (Place, Span) {
    let before = &text[..cursor];
    let (mut tokens, error) = tokenize_lenient(before);
    tokens.retain(|token| token.token != Token::End);
    if let Some(error) = error {
        let start = error.span.start;
        let is_text = before
            .get(start..)
            .is_some_and(|rest| rest.starts_with('\''));
        if is_text && follows_event(&tokens) {
            return (Place::EventName, Span::new(start + 1, cursor));
        }
        // A comment, or a quoted name that has no end yet.
        return (Place::Nothing, Span::new(cursor, cursor));
    }
    let mut span = Span::new(cursor, cursor);
    match tokens.last() {
        Some(Spanned {
            token: Token::Word(_),
            span: last,
        }) if last.end == cursor => {
            span = *last;
            tokens.pop();
        }
        Some(Spanned {
            token: Token::Number(_) | Token::String(_) | Token::Quoted(_),
            span: last,
        }) if last.end == cursor => {
            return (Place::Nothing, span);
        }
        _ => {}
    }
    let mut chain = Vec::new();
    while let [.., name, dot] = tokens.as_slice() {
        let (Token::Word(name) | Token::Quoted(name), Token::Symbol(".")) =
            (&name.token, &dot.token)
        else {
            break;
        };
        chain.insert(0, name.clone());
        tokens.truncate(tokens.len() - 2);
    }
    if matches!(
        tokens.last(),
        Some(Spanned {
            token: Token::Symbol("."),
            ..
        })
    ) {
        return (Place::Nothing, span);
    }
    let table = chain.is_empty()
        && tokens
            .last()
            .is_some_and(|last| is_word(last, &["from", "join"]));
    let place = match table {
        true => Place::Table,
        false => Place::Field(chain),
    };
    (place, span)
}

fn is_word(token: &Spanned, words: &[&str]) -> bool {
    match &token.token {
        Token::Word(word) => words.iter().any(|other| word.eq_ignore_ascii_case(other)),
        _ => false,
    }
}

/// `event = '`, or `event IN ('a', '`.
fn follows_event(tokens: &[Spanned]) -> bool {
    let mut rest = tokens.iter().rev();
    let Some(last) = rest.next() else {
        return false;
    };
    match &last.token {
        Token::Symbol("=" | "==" | "!=" | "<>") => {
            rest.next().is_some_and(|t| is_word(t, &["event"]))
        }
        Token::Symbol("," | "(") => {
            let listed = |token: &&Spanned| {
                matches!(token.token, Token::Symbol("," | "(") | Token::String(_))
            };
            let mut rest = rest.skip_while(listed);
            rest.next().is_some_and(|token| is_word(token, &["in"]))
                && rest
                    .find(|token| !is_word(token, &["not"]))
                    .is_some_and(|t| is_word(t, &["event"]))
        }
        _ => false,
    }
}

/// Names in the whole text: tables with their alias, aliases of columns, and
/// queries of `WITH`.
struct Names {
    tables: Vec<(String, View)>,
    aliases: Vec<String>,
    withs: Vec<String>,
}

fn names(text: &str, cursor: usize) -> Names {
    // Without the word at the cursor, which is not finished.
    let (tokens, _) = tokenize_lenient(text);
    let word = |index: usize| match tokens.get(index).map(|token| &token.token) {
        Some(Token::Word(name)) if !hogql::parser::is_reserved(name) => Some(name.clone()),
        Some(Token::Quoted(name)) => Some(name.clone()),
        _ => None,
    };
    let mut names = Names {
        tables: vec![],
        aliases: vec![],
        withs: vec![],
    };
    for (index, token) in tokens.iter().enumerate() {
        if is_word(token, &["from", "join"]) {
            let Some(name) = word(index + 1) else {
                continue;
            };
            let Some(view) = table(&name) else {
                continue;
            };
            let named = tokens
                .get(index + 2)
                .is_some_and(|token| is_word(token, &["as"]));
            let alias = word(index + if named { 3 } else { 2 });
            names.tables.push((alias.unwrap_or(name), view));
        } else if is_word(token, &["as"]) && token.span.end != cursor {
            let query = matches!(
                tokens.get(index + 1),
                Some(Spanned {
                    token: Token::Symbol("("),
                    ..
                })
            );
            if query && index > 0 {
                names.withs.extend(word(index - 1));
            } else {
                names.aliases.extend(word(index + 1));
            }
        }
    }
    names
}

/// `1` event, `2` person, `3` group, as in Postgres.
enum Properties {
    Of(i16, Option<i16>),
    Columns(View),
    None,
}

fn follow(chain: &[String], names: &Names, target: &Target) -> Properties {
    let mut view = names.tables.first().map_or(View::Events, |(_, view)| *view);
    let mut rest = chain;
    if let [first, more @ ..] = chain {
        if let Some((_, named)) = names.tables.iter().find(|(name, _)| name == first) {
            view = *named;
            rest = more;
        } else if let Some((_, other)) = names.tables.iter().find(|(_, view)| *view == View::Events)
        {
            view = *other;
        }
    }
    let group = |name: &String| group_index(name, &target.environment);
    match (view, rest) {
        (_, []) => return Properties::Columns(view),
        (View::Events, [name, more @ ..]) if name == "person" => {
            (view, rest) = (View::Persons, more);
        }
        (View::Events, [name, more @ ..]) if name == "session" => {
            (view, rest) = (View::Sessions, more);
        }
        (View::Events, [name, more @ ..]) if group(name).is_some() => {
            (view, rest) = (View::Groups(group(name)), more);
        }
        _ => {}
    }
    match (view, rest) {
        (_, []) => Properties::Columns(view),
        (_, [name]) if name == "properties" => match view {
            View::Events => Properties::Of(1, None),
            View::Persons => Properties::Of(2, None),
            View::Groups(index) => Properties::Of(3, index.map(i16::from)),
            _ => Properties::None,
        },
        _ => Properties::None,
    }
}

pub(crate) async fn autocomplete(
    postgres: &sqlx::PgPool,
    request: AutocompleteRequest,
    target: &Target,
) -> Result<Vec<Suggestion>, ApiError> {
    if request.query.len() > hogql::parser::MAX_LENGTH {
        return Err(ApiError::invalid("query", "The text is too long."));
    }
    let look = move || {
        let cursor = from_utf16(&request.query, request.position);
        let found = place(&request.query, cursor);
        let names = names(&request.query, cursor);
        Ok::<_, QueryError>((request, found, names))
    };
    let (request, (place, span), names) = aside(look).await.map_err(QueryError::for_reader)?;
    let text = &request.query;
    let prefix = &text[span.start..span.end];
    let (start, end) = (to_utf16(text, span.start), to_utf16(text, span.end));
    let mut found = Vec::new();
    let mut add = |kind, label: &str, detail: &str| {
        let insert = match kind {
            SuggestionKind::Event => {
                let text = label.replace('\\', "\\\\").replace('\'', "\\'");
                // The quote at the end may be there already.
                match text_follows(&request.query, span.end) {
                    true => text,
                    false => format!("{text}'"),
                }
            }
            SuggestionKind::Property | SuggestionKind::Column => {
                let name = ExprKind::Field(vec![label.to_owned()]);
                Expr::from(name).to_string()
            }
            SuggestionKind::Function => format!("{label}("),
            _ => label.to_owned(),
        };
        let (label, detail) = (label.to_owned(), detail.to_owned());
        found.push(Suggestion {
            label,
            insert,
            kind,
            detail,
            start,
            end,
        });
    };
    let project = target.team.project_id;
    match place {
        Place::Nothing => {}
        Place::EventName => {
            for (name, _) in search(postgres, project, None, prefix).await? {
                add(SuggestionKind::Event, &name, "Event");
            }
        }
        Place::Table => {
            for name in names.withs {
                add(SuggestionKind::Table, &name, "From this query");
            }
            for (name, _, about) in TABLES {
                add(SuggestionKind::Table, name, about);
            }
        }
        Place::Field(chain) => match follow(&chain, &names, target) {
            Properties::None => {}
            Properties::Of(owner, group) => {
                for (name, kind) in search(postgres, project, Some((owner, group)), prefix).await? {
                    let kind = kind.as_deref().unwrap_or("String");
                    add(SuggestionKind::Property, &name, kind);
                }
            }
            Properties::Columns(view) => {
                if chain.is_empty() {
                    for alias in &names.aliases {
                        add(SuggestionKind::Column, alias, "From this query");
                    }
                    for (name, _) in &names.tables {
                        add(SuggestionKind::Table, name, "Table");
                    }
                }
                for column in view.columns() {
                    add(SuggestionKind::Column, column.name, column.about);
                }
                if view == View::Events {
                    add(SuggestionKind::Column, "person", "The person of the event");
                    add(
                        SuggestionKind::Column,
                        "session",
                        "The session of the event",
                    );
                    for (name, _) in &target.environment.group_types {
                        add(SuggestionKind::Column, name, "The group of the event");
                    }
                }
                if chain.is_empty() {
                    for name in functions::names() {
                        add(SuggestionKind::Function, name, "Function");
                    }
                    for keyword in KEYWORDS.split_whitespace() {
                        add(SuggestionKind::Keyword, keyword, "Keyword");
                    }
                }
            }
        },
    }
    let prefix = prefix.to_lowercase();
    // Names that begin with the text come first, then those that have it inside.
    let rank = |item: &Suggestion| {
        let label = item.label.to_lowercase();
        let at = label.find(&prefix)?;
        let order = match item.kind {
            SuggestionKind::Column | SuggestionKind::Event | SuggestionKind::Property => 0,
            SuggestionKind::Table => 1,
            SuggestionKind::Keyword => 2,
            SuggestionKind::Function => 3,
        };
        // `browser` finds `$browser`.
        let begins = at == 0 || (at == 1 && label.starts_with('$'));
        Some((!begins, order, label.len(), label))
    };
    let mut ranked: Vec<_> = found
        .into_iter()
        .filter_map(|item| Some((rank(&item)?, item)))
        .collect();
    ranked.sort_by(|(a, _), (b, _)| a.cmp(b));
    ranked.dedup_by(|(_, a), (_, b)| a.label == b.label && a.kind == b.kind);
    ranked.truncate(MAX_SUGGESTIONS);
    Ok(ranked.into_iter().map(|(_, item)| item).collect())
}

fn text_follows(text: &str, at: usize) -> bool {
    text.get(at..).is_some_and(|rest| rest.starts_with('\''))
}

/// Names of events, or of properties with their type, that contain `part`.
async fn search(
    postgres: &sqlx::PgPool,
    project: ProjectId,
    properties: Option<(i16, Option<i16>)>,
    part: &str,
) -> Result<Vec<(String, Option<String>)>, sqlx::Error> {
    let sql = match properties {
        None => {
            "SELECT name, NULL::text FROM event_definitions \
             WHERE project_id = $1 AND NOT hidden AND strpos(lower(name), lower($2)) > 0 \
             ORDER BY strpos(lower(name), lower($2)) > 2, length(name), name LIMIT 100"
        }
        Some(_) => {
            "SELECT name, property_type FROM property_definitions \
             WHERE project_id = $1 AND NOT hidden AND strpos(lower(name), lower($2)) > 0 \
             AND type = $3 AND ($4::smallint IS NULL OR group_type_index = $4) \
             ORDER BY strpos(lower(name), lower($2)) > 2, length(name), name LIMIT 100"
        }
    };
    let query = sqlx::query_as(sql).bind(project).bind(part);
    match properties {
        None => query.fetch_all(postgres).await,
        Some((owner, group)) => query.bind(owner).bind(group).fetch_all(postgres).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `|` is the cursor.
    fn at(text: &str) -> (Place, String) {
        let cursor = text.find('|').unwrap_or(text.len());
        let text = text.replacen('|', "", 1);
        let (place, span) = place(&text, cursor);
        (place, text[span.start..span.end].to_owned())
    }

    #[test]
    fn finds_the_place() {
        let chain =
            |names: &[&str]| Place::Field(names.iter().map(|name| (*name).to_owned()).collect());
        for (text, expected, part) in [
            ("SELECT ev|", chain(&[]), "ev"),
            ("SELECT | FROM events", chain(&[]), ""),
            (
                "SELECT properties.$br| FROM events",
                chain(&["properties"]),
                "$br",
            ),
            (
                "SELECT person.properties.|",
                chain(&["person", "properties"]),
                "",
            ),
            ("SELECT 1 FROM ev|", Place::Table, "ev"),
            ("SELECT 1 FROM events e JOIN |", Place::Table, ""),
            (
                "SELECT 1 FROM events WHERE event = '$pa|",
                Place::EventName,
                "$pa",
            ),
            (
                "SELECT 1 FROM events WHERE event NOT IN ('a', 'b|",
                Place::EventName,
                "b",
            ),
            (
                "SELECT 1 FROM events WHERE distinct_id = 'b|",
                Place::Nothing,
                "",
            ),
            ("SELECT 'a'|", Place::Nothing, ""),
            ("SELECT 12|", Place::Nothing, ""),
            ("SELECT 1 /* a|", Place::Nothing, ""),
            ("|", chain(&[]), ""),
        ] {
            assert_eq!(at(text), (expected, part.to_owned()), "{text}");
        }
    }

    #[test]
    fn positions_count_utf16() {
        let text = "a😀é'";
        for (utf8, utf16) in [(0, 0), (1, 1), (5, 3), (7, 4), (8, 5)] {
            assert_eq!(to_utf16(text, utf8), utf16);
            assert_eq!(from_utf16(text, utf16), utf8);
        }
        assert_eq!(from_utf16(text, 99), text.len());
    }

    #[test]
    fn finds_names_in_the_text() {
        let found = names(
            "WITH a AS (SELECT 1) SELECT x AS y, e. FROM events AS e JOIN persons p JOIN a",
            5,
        );
        assert_eq!(
            found.tables,
            [
                ("e".to_owned(), View::Events),
                ("p".to_owned(), View::Persons)
            ]
        );
        assert_eq!(
            (found.withs, found.aliases),
            (vec!["a".to_owned()], vec!["y".to_owned(), "e".to_owned()])
        );
    }
}
