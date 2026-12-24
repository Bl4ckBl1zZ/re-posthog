//! The order of the lists of persons and groups, as their pages ask for it.

use app_core::error::ApiError;
use serde_json::Value;

/// A property or column, or any HogQL.
#[derive(Debug, PartialEq)]
pub(super) struct Order {
    hogql: String,
    descending: bool,
    /// Says nothing that the list does not show. Other HogQL can read all data of the team.
    pub(super) is_plain: bool,
}

/// `$name` or `` `any name` ``, as in HogQL.
fn is_name(text: &str) -> bool {
    let is_word = |text: &str| {
        let first = text.chars().next();
        first.is_some_and(|c| !c.is_ascii_digit())
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$'))
    };
    let quoted = text
        .strip_prefix('`')
        .and_then(|text| text.strip_suffix('`'));
    match quoted {
        Some(name) => !name.is_empty() && !name.contains(['`', '\\']),
        None => is_word(text),
    }
}

/// In HogQL. Letters and digits only would leave out most names that people give.
fn quoted(name: &str) -> String {
    format!("`{}`", name.replace('\\', "\\\\").replace('`', "\\`"))
}

impl Order {
    /// Such as `properties.email DESC`. `columns` are those of the table, and `names` the
    /// properties that a person is shown by.
    pub(super) fn parse(text: &str, columns: &[&str], names: &[String]) -> Result<Self, ApiError> {
        let text = text.trim();
        let (hogql, descending) = match text.rsplit_once(char::is_whitespace) {
            Some((rest, word)) if word.eq_ignore_ascii_case("desc") => (rest.trim(), true),
            Some((rest, word)) if word.eq_ignore_ascii_case("asc") => (rest.trim(), false),
            _ => (text, false),
        };
        if hogql.is_empty() || hogql.len() > 10_000 {
            return Err(ApiError::invalid("order_by", "Is empty or too long."));
        }
        if hogql == "person_display_name" && !names.is_empty() {
            let names = names.iter().map(|name| {
                let name = quoted(name);
                format!("nullIf(toString(properties.{name}), '')")
            });
            let names: Vec<_> = names.collect();
            return Ok(Self {
                hogql: format!("coalesce({}, NULL)", names.join(", ")),
                descending,
                is_plain: true,
            });
        }
        let is_property = hogql.strip_prefix("properties.").is_some_and(is_name);
        Ok(Self {
            is_plain: is_property || columns.contains(&hogql),
            hogql: hogql.to_owned(),
            descending,
        })
    }

    /// What comes after `ORDER BY`. The key decides between the same values, or pages
    /// would show some rows twice and others never.
    pub(super) fn clause(&self, key: &str) -> String {
        let direction = if self.descending { "DESC" } else { "ASC" };
        format!("({}) {direction} NULLS LAST, {key} ASC", self.hogql)
    }

    /// The order that the list of persons has anyway, for which Postgres has an index.
    pub(super) fn is_newest_first(&self) -> bool {
        self.hogql == "created_at" && self.descending
    }
}

/// The first column of an answer as text.
pub(super) fn first_column(results: &Value) -> Vec<String> {
    let rows = results.as_array().into_iter().flatten();
    rows.filter_map(|row| Some(row[0].as_str()?.to_owned()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clause(text: &str) -> (String, bool) {
        let order = Order::parse(text, &["created_at"], &["email".into(), "a`b".into()]);
        let order = order.unwrap();
        (order.clause("id"), order.is_plain)
    }

    #[test]
    fn orders() {
        for (text, expected, is_plain) in [
            (
                "created_at desc",
                "(created_at) DESC NULLS LAST, id ASC",
                true,
            ),
            (
                "properties.$os",
                "(properties.$os) ASC NULLS LAST, id ASC",
                true,
            ),
            (
                "properties.`my name` DESC",
                "(properties.`my name`) DESC NULLS LAST, id ASC",
                true,
            ),
            (
                "person_display_name ASC",
                "(coalesce(nullIf(toString(properties.`email`), ''), \
                 nullIf(toString(properties.`a\\`b`), ''), NULL)) ASC NULLS LAST, id ASC",
                true,
            ),
            (
                "last_seen_at",
                "(last_seen_at) ASC NULLS LAST, id ASC",
                false,
            ),
            (
                "properties.a, (SELECT 1) ASC",
                "(properties.a, (SELECT 1)) ASC NULLS LAST, id ASC",
                false,
            ),
        ] {
            assert_eq!(clause(text), (expected.to_owned(), is_plain), "{text}");
        }
        for wrong in ["", " ", "DESC DESC DESC".repeat(1_000).as_str()] {
            assert!(Order::parse(wrong, &[], &[]).is_err(), "{wrong}");
        }
    }
}
