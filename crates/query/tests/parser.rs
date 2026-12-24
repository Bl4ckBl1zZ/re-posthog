//! What the parser accepts, and what it says when it does not.
#![allow(clippy::unwrap_used)]

use app_query::hogql::build::*;
use app_query::hogql::{parse_expr, parse_query};
use proptest::prelude::*;

/// Text, and how the tree is written back.
fn check(text: &str, expected: &str) {
    let expr = parse_expr(text).unwrap_or_else(|error| panic!("{text}: {}", error.describe(text)));
    assert_eq!(expr.to_string(), expected, "{text}");
    let again = parse_expr(expected).unwrap_or_else(|error| panic!("{expected}: {error}"));
    assert_eq!(again.to_string(), expected, "reading {expected} again");
}

fn error(text: &str) -> String {
    match parse_query(text) {
        Ok(query) => panic!("{text} was read as {query}"),
        Err(error) => error.describe(text),
    }
}

#[test]
fn expressions() {
    for (text, expected) in [
        ("1 + 2 * 3 - 4", "(1 + (2 * 3)) - 4"),
        ("a = 1 and b or not c", "((a = 1) AND b) OR not(c)"),
        ("not a = b", "not(a = b)"),
        ("not(a) = b", "not(a) = b"),
        ("a between 1 and 2 and b", "(a BETWEEN 1 AND 2) AND b"),
        ("a not between 1 and 2", "a NOT BETWEEN 1 AND 2"),
        ("a ?? b || c || 'd'", "ifNull(a, concat(b, c, 'd'))"),
        ("concat(a, b) || c", "concat(a, b, c)"),
        ("a ? b : c ? d : e", "if(a, b, if(c, d, e))"),
        ("a is not null", "isNotNull(a)"),
        ("x not in (1, 2)", "x NOT IN (1, 2)"),
        ("x in cohort 3", "x IN COHORT 3"),
        (
            "x not in cohort 'big spenders'",
            "x NOT IN COHORT 'big spenders'",
        ),
        ("a =~ 'x' and b !~* 'y'", "(a =~ 'x') AND (b !~* 'y')"),
        ("properties.$browser", "properties.$browser"),
        ("properties['a b'].c", "properties['a b'].c"),
        ("person.properties.`a-b`", "person.properties.`a-b`"),
        ("t.1.2", "(t).1.2"),
        ("(1, 'a').1", "(1, 'a').1"),
        ("arr[1][-1]", "arr[1][-1]"),
        ("quantile(0.9)(x)", "quantile(0.9)(x)"),
        ("count(distinct x)", "count(DISTINCT x)"),
        ("count() filter (where a)", "count() FILTER (WHERE a)"),
        (
            "arrayMap(x -> x + 1, [1, 2,])",
            "arrayMap((x) -> x + 1, [1, 2])",
        ),
        ("arrayMap((x, y) -> x, a, b)", "arrayMap((x, y) -> x, a, b)"),
        ("interval 7 day", "INTERVAL 7 DAY"),
        ("interval '2 hours'", "INTERVAL 2 HOUR"),
        ("now() - interval 1 week", "now() - (INTERVAL 1 WEEK)"),
        ("x::int", "CAST(x AS int)"),
        ("cast(x as String)", "CAST(x AS String)"),
        ("date '2024-01-01'", "toDate('2024-01-01')"),
        (
            "case a when 1 then 2 else 3 end",
            "CASE a WHEN 1 THEN 2 ELSE 3 END",
        ),
        ("case when a then 2 end", "CASE WHEN a THEN 2 END"),
        ("(a, b)", "(a, b)"),
        ("(a,)", "(a,)"),
        ("-x + -1", "negate(x) + (-1)"),
        ("1.50 + .5 + 1e3 + 0x1F", "((1.5 + 0.5) + 1000.0) + 31"),
        (r"'it''s' || 'a\'b\\\d'", r"concat('it\'s', 'a\'b\\\\d')"),
        ("{variables.country} = 'x'", "{variables.country} = 'x'"),
        (
            "{filters(min(a) as timestamp, null as `$browser`, b.c = 1 as 'my plan',)}",
            "{filters(min(a) AS 'timestamp', NULL AS '$browser', b.c = 1 AS 'my plan')}",
        ),
        (
            "{filters.previous(a as timestamp)} and b",
            "{filters.previous(a AS 'timestamp')} AND b",
        ),
        (
            "{filters.breakdown(a as plan)}",
            "{filters.breakdown(a AS 'plan')}",
        ),
        ("{filters.interval('week')}", "{filters.interval('week')}"),
        ("(select 1)", "(SELECT 1)"),
        ("((select 1) + 1)", "(SELECT 1) + 1"),
        (
            "x in ((select 1) union all (select 2))",
            "x IN ((SELECT 1) UNION ALL (SELECT 2))",
        ),
        (
            "row_number() over (partition by a order by b desc rows between 1 preceding and current row)",
            "row_number() OVER (PARTITION BY a ORDER BY b DESC ROWS BETWEEN 1 PRECEDING AND CURRENT ROW)",
        ),
        ("a /* note */ + -- more\n b", "a + b"),
        ("left(a, 2) = right(b, 2)", "left(a, 2) = right(b, 2)"),
        ("first + date + `select`", "(first + date) + `select`"),
    ] {
        check(text, expected);
    }
}

#[test]
fn queries() {
    for (text, expected) in [
        ("select 1;", "SELECT 1"),
        (
            "select distinct a x, b as `y z`, n: count(), from events e where a prewhere_",
            "",
        ),
        (
            "select e.* from events e left join persons as p on e.person_id = p.id where 1 group by a, b \
             having c order by d desc nulls last, e limit 2 by a limit 10 offset 5",
            "SELECT e.* FROM events AS e LEFT JOIN persons AS p ON e.person_id = p.id WHERE 1 GROUP BY a, b \
             HAVING c ORDER BY d DESC NULLS LAST, e LIMIT 2 BY a LIMIT 10 OFFSET 5",
        ),
        (
            "select a from t prewhere b where c",
            "SELECT a FROM t WHERE b AND c",
        ),
        (
            "select a from t limit 5, 10",
            "SELECT a FROM t LIMIT 10 OFFSET 5",
        ),
        (
            "with a as (select 1), 2 as b select * from a union all select b",
            "WITH a AS (SELECT 1), 2 AS b (SELECT * FROM a) UNION ALL (SELECT b)",
        ),
        ("(select 1) limit 1", "(SELECT 1) LIMIT 1"),
        (
            "select a from t any left join u using (a, b), v",
            "SELECT a FROM t LEFT ANY JOIN u USING (a, b) CROSS JOIN v",
        ),
        (
            "select a from t left array join b as c, d",
            "SELECT a FROM t LEFT ARRAY JOIN b AS c, d",
        ),
        (
            "select sum(a) over w from t window w as (order by b)",
            "SELECT sum(a) OVER w FROM t WINDOW w AS (ORDER BY b)",
        ),
    ] {
        if expected.is_empty() {
            assert!(parse_query(text).is_err());
            continue;
        }
        let query = parse_query(text).unwrap_or_else(|error| panic!("{}", error.describe(text)));
        assert_eq!(query.to_string(), expected);
        assert_eq!(parse_query(expected).unwrap().to_string(), expected);
    }
}

#[test]
fn errors_say_where_and_what_to_do() {
    for (text, expected) in [
        ("", "Expected `SELECT`, but the text ends."),
        (
            "select",
            "Expected an expression, but the text ends. (line 1, column 7)",
        ),
        (
            "select a\nfrom events\nwhere b && c",
            "Expected the end of the query, but found `&`. (line 3, column 9) Write `AND`.",
        ),
        (
            "select * from remote(10)",
            "Table functions such as `remote()` are not supported. (line 1, column 15) \
             For a series of numbers, write `numbers(n)`.",
        ),
        (
            "select <a href='x'>b</i> from events",
            "Expected `a`, but found `i`. (line 1, column 23)",
        ),
        (
            "select f'a{b' from events",
            "A `{` in this text is not closed. (line 1, column 9) Add `}`.",
        ),
        (
            "select 1 settings max_threads = 1",
            "`SETTINGS` is not supported. (line 1, column 10) Settings are fixed for all queries.",
        ),
        (
            "select 'abc",
            "This string is not closed. (line 1, column 8) Add ' at its end.",
        ),
        (
            "select a from b union select 1",
            "Expected `ALL` or `DISTINCT` after `UNION`, but found `select`. (line 1, column 23) Write `UNION ALL` to keep equal rows, or `UNION DISTINCT`.",
        ),
        (
            "select 1; drop table events",
            "Expected the end of the query, but found `drop`. (line 1, column 11)",
        ),
        (
            "select 1; select 2",
            "A second query begins here. (line 1, column 11) Only one can run at a time.",
        ),
        (
            "insert into events values (1)",
            "Expected `SELECT`, but found `insert`. (line 1, column 1)",
        ),
        (
            "select a[1:2]",
            "A slice is not supported. (line 1, column 11) Use `arraySlice(array, from, length)`.",
        ),
        (
            "select 12abc",
            "`12abc` is not a number. (line 1, column 8)",
        ),
        (
            "select {filters(a)}",
            "Expected `AS`, but found `)`. (line 1, column 18)",
        ),
        (
            "select {filters()}",
            "`{filters(...)}` needs a column. (line 1, column 17) Write `{filters(my_column AS timestamp)}`.",
        ),
        (
            "select {filters(a as timestamp, b as 'timestamp')}",
            "`{filters(...)}` has `timestamp` more than once. (line 1, column 38)",
        ),
        (
            "select from events",
            "Expected an expression, but found `from`. (line 1, column 8) If `from` is a column, put it in backticks.",
        ),
    ] {
        assert_eq!(error(text), expected, "{text}");
    }
}

/// The compiler and printer are recursive, so the parser must refuse deep trees
/// however they are written.
#[test]
fn depth_is_bounded() {
    let repeat = |before: &str, inner: &str, after: &str| {
        let n = 5000;
        format!("select {}{inner}{}", before.repeat(n), after.repeat(n))
    };
    for text in [
        repeat("(", "1", ")"),
        repeat("[", "1", "]"),
        repeat("f(", "1", ")"),
        repeat("{filters(", "1", " as a)}"),
        repeat("not ", "1", ""),
        repeat("- ", "1", ""),
        repeat("", "1", " + 1"),
        repeat("", "a", "[1]"),
        repeat("", "f()", ".b"),
        repeat("", "a", "::int"),
        repeat("", "a", " = 1"),
        repeat("", "a", " is null"),
        repeat("a ? ", "1", " : 2"),
        repeat("a -> ", "1", ""),
        repeat("case when ", "1", " then 1 end"),
        repeat("(select ", "1", ")"),
        repeat("f(1 + 1 + 1 + 1 + ", "1", ")"),
        // Each level is low, together they are not.
        repeat("(", "1", " + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1)"),
        format!(
            "select 1 from {}select 1{}",
            "(select 1 from (".repeat(5000),
            "))".repeat(5000)
        ),
        "(".repeat(100_000),
    ] {
        let message = error(&text);
        let short = &text[..40];
        assert!(message.contains("levels deep"), "{short}: {message}");
    }
}

#[test]
fn long_lists_are_not_deep() {
    let n = 5000;
    for text in [
        format!("select 1{}", " and a = 1".repeat(n)),
        format!("select 1{}", " or a = 1 + 1".repeat(n)),
        format!("select 'a'{}", " || b".repeat(n)),
        format!("select a{}", ", b + 1".repeat(n)),
        format!("select 1{}", " union all select 1".repeat(n)),
    ] {
        parse_query(&text).unwrap();
    }
}

#[test]
fn templates_take_any_value() {
    let evil = "'; DROP TABLE events --";
    let query = query_template(
        "select 1 from events where {where}",
        &[("where", eq(property("a"), evil))],
    );
    let query = query.unwrap().to_string();
    assert_eq!(
        query,
        r"SELECT 1 FROM events WHERE properties.a = '\'; DROP TABLE events --'"
    );
    assert!(expr_template("{a} + {b}", &[("a", 1.into())]).is_err());
}

/// Pieces of queries, to reach deeper than random characters do.
fn fragments() -> impl Strategy<Value = String> {
    let words = prop::sample::select(vec![
        "select",
        "from",
        "events",
        "where",
        "(",
        ")",
        "[",
        "]",
        "{",
        "}",
        ",",
        ".",
        "+",
        "-",
        "*",
        "/",
        "=",
        "!=",
        "->",
        "::",
        "?",
        ":",
        "??",
        "?.",
        "||",
        "and",
        "or",
        "not",
        "in",
        "between",
        "is",
        "null",
        "case",
        "when",
        "then",
        "else",
        "end",
        "union",
        "all",
        "with",
        "as",
        "join",
        "left",
        "on",
        "using",
        "group",
        "by",
        "order",
        "limit",
        "offset",
        "over",
        "window",
        "interval",
        "day",
        "'a'",
        "1",
        "2.5",
        "a",
        "f(",
        "count(",
        "distinct",
        "cohort",
        "`x`",
        "--",
        "/*",
        "*/",
        "'",
        "\\",
        "array",
        "having",
        "$b",
        "é",
        "\0",
        ";",
        "filter",
        "rows",
        "preceding",
        "like",
        "cast(",
    ]);
    prop::collection::vec(words, 0..60).prop_map(|words| words.join(" "))
}

#[test]
fn nothing_can_be_taken_from_an_asterisk() {
    for text in [
        "select * . 1 null",
        "select *.1",
        "select * . a",
        "select t.* . 1 from t",
        "select *[1]",
        "select *::int",
    ] {
        assert!(parse_query(text).is_err(), "{text}");
    }
    for text in [
        "select * from t",
        "select t.*, 1 from t",
        "select count(*)::int",
    ] {
        let written = parse_query(text).unwrap().to_string();
        assert_eq!(parse_query(&written).unwrap().to_string(), written);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 20_000, ..ProptestConfig::default() })]

    #[test]
    fn never_panics_on_any_text(text in any::<String>()) {
        let _ = parse_query(&text);
        let _ = parse_expr(&text);
    }

    #[test]
    fn what_is_read_can_be_written_and_read_again(text in fragments()) {
        for text in [text.clone(), format!("select {text}")] {
            if let Ok(query) = parse_query(&text) {
                let written = query.to_string();
                let again = parse_query(&written);
                prop_assert!(again.is_ok(), "{text}\n{written}\n{again:?}");
                prop_assert_eq!(again.unwrap().to_string(), written);
            }
        }
    }
}
