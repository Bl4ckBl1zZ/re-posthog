//! Nothing of PostHog may be lost without saying so. Each column of a copied table, each
//! setting of an environment and each key of a stored query is read by our code, or it is in
//! `forgotten/ledger.json` with what happens to it:
//!
//! - `lost`: somebody has set it, and neither `check` nor the copy says that it is lost. These
//!   are open work. Read or name it, and take it off the list.
//! - `elsewhere`: something else says it, or reads it in a way that this test does not see.
//! - `own`: PostHog's own notes. Nobody misses them.
//!
//! It compares words of the source code, so a column can count as read when only its name is
//! used near the table. It needs no database.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

type Names = BTreeSet<String>;

#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Places {
    lost: BTreeMap<String, String>,
    elsewhere: BTreeMap<String, String>,
    own: Names,
}

impl Places {
    fn names(&self) -> Names {
        let told = self.lost.keys().chain(self.elsewhere.keys());
        told.chain(&self.own).cloned().collect()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    /// Of tables of PostHog that are copied.
    columns: BTreeMap<String, Places>,
    /// Columns of `posthog_team`. All are stored here, so the question is who uses them.
    settings: Places,
    /// Keys of stored queries, by the name of the object in PostHog's schema.
    queries: BTreeMap<String, Places>,
    /// Columns of our tables that the copy leaves as they are for a new row.
    empty_here: BTreeMap<String, Places>,
}

fn root() -> PathBuf {
    // Without `..`: a path through `crates/migrate` would count as a part of this crate.
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.ancestors().nth(2).unwrap().to_owned()
}

fn ledger() -> Ledger {
    serde_json::from_str(include_str!("forgotten/ledger.json")).unwrap()
}

fn known() -> Value {
    let path = root().join("docs/compat/migration/postgres-columns.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn keys(value: &Value) -> Names {
    value.as_object().unwrap().keys().cloned().collect()
}

/// Files below a folder with one of these endings, without tests.
fn files(folder: &Path, endings: &[&str], found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if !["tests", "target", "node_modules"].contains(&name.as_str()) {
                files(&path, endings, found);
            }
        } else if endings.iter().any(|ending| name.ends_with(ending))
            && !name.contains(".test.")
            && !["schema.d.ts", "tests.rs"].contains(&name.as_str())
        {
            found.push(path);
        }
    }
}

/// Without comments and unit tests.
fn code(path: &Path) -> String {
    let text = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let text = text.split("#[cfg(test)]\nmod tests").next().unwrap();
    let lines = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"));
    lines.collect::<Vec<_>>().join("\n")
}

fn words(text: &str) -> BTreeSet<&str> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.split(|c| !is_word(c))
        .filter(|word| !word.is_empty())
        .collect()
}

/// A function, a constant or another item of a file, or one entry of a list of tables.
struct Item {
    /// Of a function.
    name: Option<String>,
    text: String,
}

struct File {
    items: Vec<Item>,
    /// `const TABLE: &str = "posthog_survey";`
    constants: BTreeMap<String, String>,
}

impl File {
    fn read(path: &Path) -> Self {
        let text = code(path);
        let mut parts: Vec<String> = Vec::new();
        for line in text.lines() {
            // An item starts at the left with a word, and an entry of a list one step in.
            let is_new = line.starts_with(|c: char| c.is_ascii_lowercase())
                || line == "    Spec {"
                || line == "    rules("
                || line.starts_with("    rules(TAG");
            if is_new || parts.is_empty() {
                parts.push(String::new());
            }
            let part = parts.last_mut().unwrap();
            part.push_str(line);
            part.push('\n');
        }
        let mut constants = BTreeMap::new();
        let mut items = Vec::new();
        for text in parts {
            let start = text.split(['(', '<', '{']).next().unwrap_or_default();
            let name = start
                .split_once("fn ")
                .map(|(_, name)| name.trim().to_owned());
            if let Some((before, after)) = text.split_once(": &str =")
                && let Some(name) = before.split_whitespace().last()
                && let Some(value) = after.split('"').nth(1)
                && before.contains("const ")
            {
                constants.insert(name.to_owned(), value.to_owned());
            }
            items.push(Item { name, text });
        }
        Self { items, constants }
    }

    /// The items with one of these words, and all functions of the file that they use.
    fn around(&self, start: impl Fn(&Item) -> bool) -> String {
        let mut taken: Vec<bool> = self.items.iter().map(start).collect();
        loop {
            let used: String = self.text(&taken);
            let used = words(&used);
            let more: Vec<usize> = (0..self.items.len())
                .filter(|n| !taken[*n])
                .filter(|n| {
                    self.items[*n]
                        .name
                        .as_deref()
                        .is_some_and(|name| used.contains(name))
                })
                .collect();
            if more.is_empty() {
                break;
            }
            for n in more {
                taken[n] = true;
            }
        }
        self.text(&taken)
    }

    fn text(&self, taken: &[bool]) -> String {
        let items = self.items.iter().zip(taken);
        items
            .filter(|(_, taken)| **taken)
            .map(|(item, _)| item.text.as_str())
            .collect()
    }

    fn about(&self, table: &str) -> String {
        let own = self.constants.iter().filter(|(_, value)| *value == table);
        let own: Vec<&str> = own.map(|(name, _)| name.as_str()).collect();
        self.around(|item| {
            let words = words(&item.text);
            words.contains(table) || own.iter().any(|name| words.contains(name))
        })
    }
}

fn migrate() -> Vec<(PathBuf, File)> {
    let mut paths = Vec::new();
    files(&root().join("crates/migrate/src"), &[".rs"], &mut paths);
    // These hold only lists of names, or work on JSON of any table.
    paths.retain(|path| {
        let name = path.file_name().unwrap();
        !["schema.rs", "instance.rs", "assigned.rs"]
            .iter()
            .any(|other| name == *other)
            && !path.components().any(|part| part.as_os_str() == "convert")
    });
    paths
        .into_iter()
        .map(|path| (path.clone(), File::read(&path)))
        .collect()
}

/// Names of tables in the list of those that are copied.
fn copied() -> Vec<String> {
    let text = code(&root().join("crates/migrate/src/check/instance.rs"));
    let list = text.split_once("pub const COPIED").unwrap().1;
    let list = list.split_once("];").unwrap().0;
    list.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// What is neither used nor on the list, and what is on the list and does not exist, or is no
/// longer lost.
fn compare(place: &str, all: &Names, unused: &Names, places: &Places, wrong: &mut Vec<String>) {
    let listed = &places.names();
    for name in places.lost.keys().filter(|name| all.contains(*name)) {
        if !unused.contains(name) {
            wrong.push(format!(
                "{place}.{name} is used now: take it off the list of what is lost"
            ));
        }
    }
    for name in unused.difference(listed) {
        wrong.push(format!(
            "{place}.{name} is not read, and the ledger does not say what happens"
        ));
    }
    for name in listed.difference(all) {
        wrong.push(format!(
            "{place}.{name} is in the ledger and does not exist"
        ));
    }
}

#[track_caller]
fn nothing(wrong: &[String]) {
    assert!(wrong.is_empty(), "{}\n", wrong.join("\n"));
}

#[test]
fn no_column_of_a_copied_table_is_forgotten() {
    let (known, ledger, files) = (known(), ledger(), migrate());
    let copied = copied();
    let (none, mut wrong) = (Places::default(), Vec::new());
    for table in ledger
        .columns
        .keys()
        .filter(|table| !copied.contains(table))
    {
        wrong.push(format!("{table} is in the ledger and is not copied"));
    }
    for table in copied.iter().filter(|table| *table != "posthog_team") {
        let all = keys(&known[table]["columns"]);
        let text: String = files.iter().map(|(_, file)| file.about(table)).collect();
        let read = words(&text);
        let unused = all.iter().filter(|name| !read.contains(name.as_str()));
        let listed = ledger.columns.get(table).unwrap_or(&none);
        compare(table, &all, &unused.cloned().collect(), listed, &mut wrong);
    }
    nothing(&wrong);
}

/// All words of the server, or of the web app too.
fn product() -> Names {
    let root = root();
    let mut paths = Vec::new();
    files(&root.join("crates"), &[".rs"], &mut paths);
    paths.retain(|path| !path.components().any(|part| part.as_os_str() == "migrate"));
    files(&root.join("web/src"), &[".ts", ".tsx"], &mut paths);
    let texts = paths.iter().map(|path| code(path));
    texts
        .flat_map(|text| {
            words(&text)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn no_setting_of_an_environment_is_forgotten() {
    let (known, ledger, product) = (known(), ledger(), product());
    let all = keys(&known["posthog_team"]["columns"]);
    let text = code(&root().join("crates/migrate/src/copy/tables.rs"));
    let own = text
        .split_once("const NOT_SETTINGS")
        .unwrap()
        .1
        .split_once("];")
        .unwrap()
        .0;
    // Those with a column of their own here, and those that `check` looks at.
    let mut read: Names = words(own).into_iter().map(str::to_owned).collect();
    for name in ["accounts.rs", "products.rs"] {
        let text = code(&root().join("crates/migrate/src/check").join(name));
        read.extend(words(&text).into_iter().map(str::to_owned));
    }
    read.insert("cookieless_server_hash_mode".into());
    let unused = all
        .iter()
        .filter(|name| !read.contains(*name) && !product.contains(*name));
    let mut wrong = Vec::new();
    let unused = unused.cloned().collect();
    compare("posthog_team", &all, &unused, &ledger.settings, &mut wrong);
    nothing(&wrong);
}

/// `minEdgeWeight` as `min_edge_weight`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// The objects of a stored query that hold what somebody has chosen.
const CHOSEN: &[&str] = &[
    "BreakdownFilter",
    "ChartSettings",
    "CompareFilter",
    "DashboardFilter",
    "DataVisualizationNode",
    "DateRange",
    "FunnelsFilter",
    "FunnelsQuery",
    "GoalLine",
    "HeatmapSettings",
    "InsightVizNode",
    "LifecycleFilter",
    "LifecycleQuery",
    "PathsFilter",
    "PathsQuery",
    "RetentionFilter",
    "RetentionQuery",
    "StickinessFilter",
    "StickinessQuery",
    "TableSettings",
    "TileFilters",
    "TrendsFilter",
    "TrendsQuery",
    "YAxisSettings",
];

#[test]
fn no_key_of_a_stored_query_is_forgotten() {
    let (ledger, product) = (ledger(), product());
    // The converter names these, and so do `check` and the page of the insight.
    let path = root().join("web/src/features/insights/lost-looks.json");
    let looks: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let path = root().join("crates/migrate/src/convert/posthog-query-schema.json");
    let schema: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let mut wrong = Vec::new();
    for name in ledger
        .queries
        .keys()
        .filter(|name| !CHOSEN.contains(&name.as_str()))
    {
        wrong.push(format!("{name} is in the ledger and is not looked at"));
    }
    for (name, own) in looks.as_object().unwrap() {
        let all = keys(&schema["definitions"][name]["properties"]);
        for key in keys(own).difference(&all) {
            wrong.push(format!("{name}.{key} is a lost look and does not exist"));
        }
    }
    for name in CHOSEN {
        let all = keys(&schema["definitions"][name]["properties"]);
        let unused = all
            .iter()
            .filter(|key| !product.contains(*key) && !product.contains(&snake(key)));
        let mut places = ledger.queries.get(*name).cloned().unwrap_or_default();
        let named = looks.get(*name).map(keys).unwrap_or_default();
        places.own.extend(named);
        compare(name, &all, &unused.cloned().collect(), &places, &mut wrong);
    }
    nothing(&wrong);
}

/// Columns of our tables, from the migrations.
fn ours() -> BTreeMap<String, Names> {
    let mut paths = Vec::new();
    files(&root().join("migrations/postgres"), &[".sql"], &mut paths);
    paths.sort();
    let mut tables: BTreeMap<String, Names> = BTreeMap::new();
    for path in paths {
        let text = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let lines = text.lines().map(|line| line.split("--").next().unwrap());
        let text = lines.collect::<Vec<_>>().join("\n");
        for statement in text.split(";\n") {
            let statement = statement.trim();
            let after = |start: &str| {
                let rest = statement.strip_prefix(start)?.trim_start();
                let rest = rest.strip_prefix("IF NOT EXISTS ").unwrap_or(rest);
                rest.split_once(|c: char| c.is_whitespace() || c == '(')
            };
            if let Some((table, rest)) = after("CREATE TABLE ") {
                let columns = rest.lines().filter_map(|line| line.strip_prefix("    "));
                let columns =
                    columns.filter(|line| line.starts_with(|c: char| c.is_ascii_lowercase()));
                let columns = columns.filter_map(|line| Some(line.split_once(' ')?.0.to_owned()));
                tables.entry(table.to_owned()).or_default().extend(columns);
            } else if let Some((table, rest)) = after("ALTER TABLE ") {
                let named = |word: &str| {
                    let parts = rest.split(word).skip(1).map(|part| {
                        let part = part.strip_prefix("IF NOT EXISTS ").unwrap_or(part);
                        let part = part.strip_prefix("IF EXISTS ").unwrap_or(part);
                        let is_end = |c: char| !c.is_ascii_alphanumeric() && c != '_';
                        part.split(is_end).next().unwrap().to_owned()
                    });
                    parts.collect::<Vec<_>>()
                };
                let columns = tables.entry(table.to_owned()).or_default();
                columns.extend(named("ADD COLUMN "));
                for gone in named("DROP COLUMN ") {
                    columns.remove(&gone);
                }
            }
        }
    }
    tables
}

/// The other direction: what we have a place for, and the copy does not fill.
#[test]
fn the_copy_fills_what_we_have_a_place_for() {
    let (ours, ledger) = (ours(), ledger());
    let mut filled: BTreeMap<String, String> = BTreeMap::new();
    for (path, file) in migrate() {
        if path.parent().unwrap().file_name().unwrap() != "copy" {
            continue;
        }
        for (n, item) in file.items.iter().enumerate() {
            let table = item.text.split_once("\n            table: \"");
            let table = table.or_else(|| item.text.split_once("\n        table: \""));
            let Some((_, rest)) = table else { continue };
            let table = rest.split('"').next().unwrap().to_owned();
            if item.text.contains("make:") {
                let place = n;
                let text = file.around(|item| std::ptr::eq(item, &raw const file.items[place]));
                filled.entry(table).or_default().push_str(&text);
            }
        }
    }
    assert!(filled.len() > 25, "{:?}", filled.keys());
    let (none, mut wrong) = (Places::default(), Vec::new());
    for (table, text) in &filled {
        let all = ours
            .get(table)
            .unwrap_or_else(|| panic!("no table {table}"));
        let read = words(text);
        let unused = all.iter().filter(|name| !read.contains(name.as_str()));
        let listed = ledger.empty_here.get(table).unwrap_or(&none);
        compare(table, all, &unused.cloned().collect(), listed, &mut wrong);
    }
    nothing(&wrong);
}
