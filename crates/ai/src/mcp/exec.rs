//! `exec`: one tool that finds, explains and calls all others, so that an assistant need not
//! have hundreds of them in its context. The commands are PostHog's.

use regex::RegexBuilder;
use serde_json::{Value, json};

use super::catalogue::{Catalogue, Choice, Listed};
use super::missing;

/// Rows of a search.
const MOST: usize = 25;
/// Letters of a pattern.
const PATTERN: usize = 800;
const GRAMMAR: &str = "Commands:\n\
    search <words or regular expression>   finds tools by name and description\n\
    info [--json] <tool>                   what a tool does and takes\n\
    schema <tool> [field.path]             JSON schema of its arguments, or of one of them\n\
    call [--json] [--confirm] <tool> <json>  runs it with these arguments\n\
    tools                                  names of all tools\n\
    help [command]                         this text\n\
    One command at a time. Arguments are one JSON object: call insight-get {\"id\": 5}";

/// The one tool for all, or one of the two that share its work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Kind {
    All,
    Reads,
    Writes,
}

#[derive(Debug, PartialEq)]
pub(super) enum Command {
    Help,
    Tools,
    Search(String),
    Info {
        name: String,
        as_json: bool,
    },
    Schema {
        name: String,
        path: String,
    },
    Call {
        name: String,
        arguments: Value,
        is_confirmed: bool,
    },
}

/// Which of the tools a name means, and what it may do.
pub(super) fn kind(name: &str, choice: &Choice) -> Option<Kind> {
    match name {
        "exec" if choice.has_exec() && !choice.split => Some(Kind::All),
        "exec-read" if choice.has_exec() && choice.split => Some(Kind::Reads),
        "exec-write" if choice.has_exec() && choice.split && !choice.only_reads => {
            Some(Kind::Writes)
        }
        _ => None,
    }
}

impl Kind {
    pub fn describe(self, only_reads: bool) -> Value {
        let (name, title, what) = match self {
            Self::All => (
                "exec",
                "All tools",
                "Finds and runs any tool of this server",
            ),
            Self::Reads => (
                "exec-read",
                "All tools that read",
                "Finds any tool, and runs those that only read",
            ),
            Self::Writes => (
                "exec-write",
                "All tools that change something",
                "Runs a tool that changes something",
            ),
        };
        let text = format!(
            "{what}, also those that are not in the list: experiments, surveys, alerts, \
             subscriptions, cohorts, actions, logs, traces, prompts, destinations, exports, \
             settings and more. Search first, look at info, then call.\n{GRAMMAR}"
        );
        let reads = only_reads || self == Self::Reads;
        json!({
            "name": name,
            "title": title,
            "description": text,
            "inputSchema": {
                "type": "object",
                "properties": {"command": {
                    "type": "string",
                    "description": "Such as: search feature flag",
                }},
                "required": ["command"],
                "additionalProperties": false,
            },
            "annotations": {
                "readOnlyHint": reads,
                "destructiveHint": !reads,
                "idempotentHint": reads,
                "openWorldHint": false,
            },
        })
    }

    /// Whether this one runs the tool. `Err` says which one does.
    pub fn check(self, listed: &Listed) -> Result<(), String> {
        let name = listed.tool.name;
        match (self, listed.tool.only_reads()) {
            (Self::Reads, false) => Err(format!("{name} changes something. Use exec-write.")),
            (Self::Writes, true) => Err(format!("{name} only reads. Use exec-read.")),
            _ => Ok(()),
        }
    }
}

fn word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    (&text[..end], text[end..].trim())
}

/// Some clients put the name of their server in front.
fn bare(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_owned()
}

impl Command {
    pub fn read(text: &str) -> Result<Self, String> {
        let (verb, mut rest) = word(text);
        let mut flags = Vec::new();
        while rest.starts_with("--") {
            let (flag, after) = word(rest);
            flags.push(flag);
            rest = after;
        }
        let allowed: &[&str] = match verb {
            "info" => &["--json"],
            "call" => &["--json", "--confirm"],
            _ => &[],
        };
        if let Some(flag) = flags.iter().find(|flag| !allowed.contains(flag)) {
            return Err(format!("{verb} has no option {flag}.\n{GRAMMAR}"));
        }
        let named = |rest: &str| match word(rest) {
            ("", _) => Err(format!("{verb} needs the name of a tool.\n{GRAMMAR}")),
            (name, rest) => Ok((bare(name), rest.to_owned())),
        };
        match verb {
            "" | "help" => Ok(Self::Help),
            "tools" => Ok(Self::Tools),
            "search" if rest.is_empty() => Err("search needs a word.".into()),
            "search" => Ok(Self::Search(rest.trim_matches('"').to_owned())),
            "info" => named(rest).map(|(name, _)| Self::Info {
                name,
                as_json: !flags.is_empty(),
            }),
            "schema" => named(rest).map(|(name, path)| Self::Schema { name, path }),
            "call" => {
                let (name, input) = named(rest)?;
                let arguments = match input.is_empty() {
                    true => json!({}),
                    false => serde_json::from_str(&input).map_err(|error| {
                        format!("The arguments must be one JSON object: {error}")
                    })?,
                };
                if !arguments.is_object() {
                    return Err("The arguments must be one JSON object.".into());
                }
                Ok(Self::Call {
                    name,
                    arguments,
                    is_confirmed: flags.contains(&"--confirm"),
                })
            }
            verb => Err(format!("There is no command {verb}.\n{GRAMMAR}")),
        }
    }
}

/// The tool, or what to say to someone who asks for one that is not there.
pub(super) fn find<'a>(
    catalogue: &'a Catalogue,
    choice: &Choice,
    name: &str,
) -> Result<&'a Listed, String> {
    match catalogue.find(name) {
        Some(listed) if choice.allows(listed) => Ok(listed),
        Some(listed) if choice.only_reads && !listed.tool.only_reads() => Err(format!(
            "{name} changes something, and this connection only reads (readonly=true)."
        )),
        Some(_) => Err(format!(
            "{name} is left out of this connection (exclude_tools)."
        )),
        // Nothing is remembered from one call to the next, so there is nothing to switch.
        None if name.starts_with("switch-") => Err(
            "This server does not remember a project. Give project_id with each call, or put it \
             into the address of the server: /mcp?project_id=<id>."
                .into(),
        ),
        None => match missing::tool(name) {
            Some(product) => Err(format!(
                "{name} belongs to {product}, which this server does not have."
            )),
            None => {
                let mut near = search(catalogue, choice, &name.replace('-', " "));
                // A name that is only misspelled comes first.
                near.sort_by_key(|listed| !is_misspelled(name, listed.tool.name));
                let near = near.iter().take(5).map(|listed| listed.tool.name);
                let near = near.collect::<Vec<_>>().join(", ");
                let near = match near.is_empty() {
                    true => String::new(),
                    false => format!(" Similar: {near}."),
                };
                Err(format!("There is no tool with the name {name}.{near}"))
            }
        },
    }
}

/// Whether two letters at most are missing, too many or wrong.
fn is_misspelled(given: &str, name: &str) -> bool {
    let name: Vec<char> = name.chars().take(100).collect();
    let mut row: Vec<usize> = (0..=name.len()).collect();
    for (line, letter) in given.chars().take(100).enumerate() {
        let mut above = std::mem::replace(&mut row[0], line + 1);
        for (place, other) in name.iter().enumerate() {
            let same = above + usize::from(letter != *other);
            above = row[place + 1];
            row[place + 1] = same.min(above + 1).min(row[place] + 1);
        }
    }
    row[name.len()] <= 2
}

/// Everything but calls.
pub(super) fn explain(
    catalogue: &Catalogue,
    choice: &Choice,
    command: &Command,
) -> Result<String, String> {
    let row = |listed: &&Listed| format!("{}: {}", listed.tool.name, listed.tool.description);
    match command {
        Command::Help => Ok(GRAMMAR.into()),
        Command::Tools => {
            let all = catalogue.all().filter(|listed| choice.allows(listed));
            Ok(all
                .map(|listed| listed.tool.name)
                .collect::<Vec<_>>()
                .join("\n"))
        }
        Command::Search(words) => {
            if words.len() > PATTERN {
                return Err(format!("Search for at most {PATTERN} letters."));
            }
            let found = search(catalogue, choice, words);
            if !found.is_empty() {
                let rows = found.iter().take(MOST).map(row).collect::<Vec<_>>();
                let more = match found.len() > MOST {
                    true => format!("\n[{MOST} of {}. Use more words.]", found.len()),
                    false => String::new(),
                };
                return Ok(format!("{}{more}", rows.join("\n")));
            }
            let own = missing::word(words);
            let own = own.map(|product| format!(" This server does not have {product}."));
            Ok(format!("Nothing found.{}", own.unwrap_or_default()))
        }
        Command::Info { name, as_json } => {
            let listed = find(catalogue, choice, name)?;
            if *as_json {
                return Ok(listed.describe().to_string());
            }
            let mut out = format!("{name}\n{}\n", listed.tool.description);
            out.push_str(match (listed.tool.only_reads(), listed.tool.is_dangerous) {
                (true, _) => "Only reads.",
                (_, true) => "Needs a confirmation: ask the user, then call with --confirm.",
                _ => "Changes something.",
            });
            out.push_str(&format!(" Scope: {}.\nArguments:\n", listed.tool.scope));
            let schema = listed.schema();
            for one in &listed.arguments {
                let about = &schema["properties"][&one.given];
                let kind = match &about["type"] {
                    Value::String(kind) => kind.clone(),
                    Value::Array(kinds) => {
                        let kinds = kinds.iter().filter_map(Value::as_str);
                        kinds
                            .filter(|kind| *kind != "null")
                            .collect::<Vec<_>>()
                            .join(" or ")
                    }
                    _ => "any".into(),
                };
                let needed = if one.is_needed { ", required" } else { "" };
                let text = about["description"].as_str().unwrap_or_default();
                let text = text.replace('\n', " ");
                out.push_str(&format!("  {} ({kind}{needed}) {text}\n", one.given));
            }
            Ok(out)
        }
        Command::Schema { name, path } => {
            let schema = find(catalogue, choice, name)?.schema();
            let mut part = &schema;
            for step in path.split('.').filter(|step| !step.is_empty()) {
                let inner = match &part["items"] {
                    Value::Null => part,
                    items => items,
                };
                part = &inner["properties"][step];
                if part.is_null() {
                    return Err(format!("{name} has no field {path}."));
                }
            }
            Ok(part.to_string())
        }
        Command::Call { .. } => Err("Not here.".into()),
    }
}

/// The best first.
fn search<'a>(catalogue: &'a Catalogue, choice: &Choice, words: &str) -> Vec<&'a Listed> {
    let all = catalogue.all().filter(|listed| choice.allows(listed));
    if words.contains(['|', '*', '[', '(', '^', '$', '\\', '+', '?']) {
        let pattern = RegexBuilder::new(words)
            .case_insensitive(true)
            .size_limit(1 << 20)
            .build();
        if let Ok(pattern) = pattern {
            let fits = |listed: &&Listed| {
                pattern.is_match(listed.tool.name) || pattern.is_match(listed.tool.description)
            };
            return all.filter(fits).collect();
        }
    }
    let lower = words.to_lowercase();
    let words = lower.split(|letter: char| !letter.is_alphanumeric());
    // The end of a word says little: flags and flag are the same.
    let words: Vec<_> = words
        .filter(|word| word.len() > 1)
        .map(|word| match word.len() {
            4.. => word.trim_end_matches('s'),
            _ => word,
        })
        .collect();
    if words.is_empty() {
        return vec![];
    }
    let mut found: Vec<(usize, &Listed)> = all
        .filter_map(|listed| {
            let about = listed.tool.description.to_lowercase();
            let points = words.iter().map(|word| {
                let is_part = listed.tool.name.split('-').any(|part| part == *word);
                let in_name = listed.tool.name.contains(word);
                let in_group = listed.group.contains(word);
                usize::from(is_part) * 3
                    + usize::from(in_name) * 4
                    + usize::from(in_group) * 2
                    + usize::from(about.contains(word))
            });
            let points: Vec<_> = points.collect();
            let hit = points.iter().filter(|points| **points > 0).count();
            // Those that have all words come first.
            (hit > 0).then(|| (hit * 100 + points.iter().sum::<usize>(), listed))
        })
        .collect();
    // Those with the same points stay in the order of their names.
    found.sort_by_key(|(points, _)| std::cmp::Reverse(*points));
    found.into_iter().map(|(_, listed)| listed).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use axum::http::HeaderMap;

    use super::*;

    fn choice(query: &str) -> Choice {
        let uri = format!("/mcp?{query}").parse().unwrap();
        Choice::new(&uri, &HeaderMap::new())
    }

    #[test]
    fn reads_commands() {
        let read = |text: &str| Command::read(text);
        assert_eq!(read(" help "), Ok(Command::Help));
        assert_eq!(read(""), Ok(Command::Help));
        assert_eq!(read("tools"), Ok(Command::Tools));
        assert_eq!(
            read("search feature flag"),
            Ok(Command::Search("feature flag".into()))
        );
        assert_eq!(
            read("info --json posthog:insight-get"),
            Ok(Command::Info {
                name: "insight-get".into(),
                as_json: true
            })
        );
        assert_eq!(
            read("schema query-trends series.math"),
            Ok(Command::Schema {
                name: "query-trends".into(),
                path: "series.math".into()
            })
        );
        assert_eq!(
            read("call --confirm --json insight-delete\n{\"id\": 5}"),
            Ok(Command::Call {
                name: "insight-delete".into(),
                arguments: json!({"id": 5}),
                is_confirmed: true
            })
        );
        assert_eq!(
            read("call projects-get"),
            Ok(Command::Call {
                name: "projects-get".into(),
                arguments: json!({}),
                is_confirmed: false
            })
        );
        for wrong in [
            "drop all",
            "call",
            "call x [1]",
            "call x {",
            "search",
            "info --confirm x",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn finds_tools() {
        let catalogue = Catalogue::new(&Value::Null);
        let first = |words: &str| {
            let found = search(&catalogue, &choice(""), words);
            found.first().map(|listed| listed.tool.name)
        };
        assert_eq!(first("launch survey"), Some("survey-launch"));
        assert!(first("feature flags").unwrap().contains("feature-flag"));
        assert_eq!(first("^experiment-launch$"), Some("experiment-launch"));
        assert_eq!(first("zzzzqq"), None);
        let reads = search(&catalogue, &choice("readonly=1"), "survey launch");
        assert!(reads.iter().all(|listed| listed.tool.only_reads()));

        let say = |text: &str| {
            let command = Command::read(text).unwrap();
            explain(&catalogue, &choice(""), &command)
        };
        assert!(say("search notebook").unwrap().contains("does not have"));
        assert!(say("info insight-delete").unwrap().contains("--confirm"));
        assert!(
            say("info notebooks-list")
                .unwrap_err()
                .contains("notebooks")
        );
        assert!(
            say("info insights-lst")
                .unwrap_err()
                .contains("insights-list")
        );
        let series = say("schema query-trends series").unwrap();
        assert!(series.contains("\"array\""), "{series}");
        assert!(say("schema query-trends x").is_err());
        assert!(say("tools").unwrap().lines().count() > 100);
    }

    #[test]
    fn two_tools_instead_of_one() {
        let catalogue = Catalogue::new(&Value::Null);
        assert_eq!(kind("exec", &choice("")), Some(Kind::All));
        assert_eq!(kind("exec-read", &choice("")), None);
        assert_eq!(kind("exec", &choice("tools=all")), None);
        let split = choice("split_writes=true");
        assert_eq!(kind("exec-write", &split), Some(Kind::Writes));
        assert_eq!(
            kind("exec-write", &choice("split_writes=1&readonly=1")),
            None
        );
        let delete = catalogue.find("insight-delete").unwrap();
        assert!(Kind::Reads.check(delete).is_err());
        assert!(Kind::Writes.check(delete).is_ok());
        assert!(Kind::All.check(delete).is_ok());
        let hints = &Kind::Reads.describe(false)["annotations"];
        assert_eq!(hints["readOnlyHint"], true);
    }
}
