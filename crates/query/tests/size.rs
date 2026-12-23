//! Small texts stay small statements, and large ones do not hold a thread for long.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use app_core::ids::TeamId;
use app_query::hogql::{Compiled, Environment, Error, Options, compile, parse_query};

fn run(hogql: &str) -> (Result<Compiled, Error>, Duration) {
    let start = Instant::now();
    let env = Environment::new(TeamId(1));
    let result = parse_query(hogql).and_then(|query| compile(&query, &env, &Options::default()));
    (result, start.elapsed())
}

fn nested(depth: usize, start: &str, wrap: impl Fn(String) -> String) -> String {
    let inner = (0..depth).fold(start.to_owned(), |inner, _| wrap(inner));
    format!("SELECT {inner} FROM events")
}

/// Every level adds the same, and does not copy what is in it.
#[test]
fn comparisons_do_not_copy_their_operands() {
    type Wrap = fn(String) -> String;
    let wraps: [Wrap; 5] = [
        |x| format!("nullIf({x} = properties.b, true)"),
        |x| format!("nullIf({x} != properties.b, true)"),
        |x| format!("nullIf(toString({x}) ILIKE properties.b, true)"),
        |x| format!("nullIf(toString({x}), '') = properties.b"),
        |x| format!("toString(toFloat(toString({x} =~ properties.b)))"),
    ];
    for wrap in wraps {
        let size = |depth| {
            let hogql = nested(depth, "properties.a", wrap);
            let (result, time) = run(&hogql);
            assert!(time < Duration::from_secs(1), "{hogql} took {time:?}");
            result.unwrap_or_else(|e| panic!("{hogql}: {e}")).sql.len()
        };
        let (one, two) = (size(9), size(18));
        assert!(two < 2 * one, "{one} and {two}\n{}", wrap("x".into()));
    }
}

/// These must copy, so there is a limit.
#[test]
fn copies_are_limited() {
    for hogql in [
        nested(30, "1", |x| format!("({x} BETWEEN 1 AND 2)")),
        nested(30, "1", |x| {
            format!("CASE {x} WHEN 1 THEN 2 WHEN 3 THEN 4 WHEN 5 THEN 6 END")
        }),
        format!(
            "WITH 1 AS a0, {} SELECT a40",
            (0..40)
                .map(|n| format!("a{n} + a{n} AS a{}", n + 1))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        (0..30).fold("SELECT * FROM events".to_owned(), |inner, _| {
            format!("SELECT *, * FROM ({inner})")
        }),
        format!("SELECT {} FROM events", "*, ".repeat(60_000) + "1"),
    ] {
        let (result, time) = run(&hogql);
        let error = result.map(|c| c.sql.len()).unwrap_err();
        assert_eq!(error.message, "The query is too large.", "{}", &hogql[..80]);
        assert!(
            time < Duration::from_secs(3),
            "{} took {time:?}",
            &hogql[..80]
        );
    }
    let few = nested(3, "1", |x| format!("({x} BETWEEN 1 AND 2)"));
    assert!(run(&few).0.is_ok());
}

/// As long as a text may be, and as many different things in it as possible.
#[test]
fn long_texts_take_little_time() {
    let many = |count: usize, item: &dyn Fn(usize) -> String| {
        (0..count).map(item).collect::<Vec<_>>().join(", ")
    };
    let columns = many(9_000, &|n| format!("1 AS c{n}"));
    for hogql in [
        format!(
            "SELECT {} FROM events",
            many(11_000, &|n| format!("properties.a{n}"))
        ),
        format!("SELECT {}", many(20_000, &|n| format!("'{n}'"))),
        format!(
            "SELECT 1 FROM events WHERE event IN ({})",
            many(20_000, &|n| format!("'{n}'"))
        ),
        format!(
            "SELECT {} FROM (SELECT {columns})",
            many(9_000, &|n| format!("c{n}"))
        ),
        format!("SELECT {}", many(8_000, &|n| format!("a{n} -> 1"))),
        format!(
            "WITH {columns} SELECT {}",
            many(9_000, &|n| format!("c{n}"))
        ),
        format!(
            "SELECT x FROM events e0 {}",
            many(6_000, &|n| format!("CROSS JOIN events e{n}")).replace(',', "")
        ),
        format!("SELECT {}", many(9_000, &|n| format!("fun{n}(1)"))),
        format!("SELECT {}1", "(".repeat(100_000)),
        "SELECT 1 + ".repeat(18_000),
    ] {
        assert!(hogql.len() < 200_000, "{} is {}", &hogql[..40], hogql.len());
        let (_, time) = run(&hogql);
        assert!(
            time < Duration::from_secs(3),
            "{} took {time:?}",
            &hogql[..60]
        );
    }
}
