//! What models cost. The table is `prices.json`, one model per line, in US dollars per
//! token. `rates` are the usual ones, `same` lists providers with exactly these, and
//! `providers` those with others. Rows with `own` win over the rest. To add a model, add a
//! line.

use std::collections::{BTreeMap, HashMap};
use std::sync::{LazyLock, Mutex, PoisonError};

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rates {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    /// Of Anthropic's cache that stays for an hour.
    pub cache_write_1h: Option<f64>,
    pub request: Option<f64>,
    pub web_search: Option<f64>,
    pub image: Option<f64>,
    pub image_output: Option<f64>,
    pub audio: Option<f64>,
    pub audio_output: Option<f64>,
    pub audio_cache: Option<f64>,
    pub image_cache: Option<f64>,
    /// Requests with more input tokens than this have the `long` rates.
    pub long_from: Option<f64>,
    pub long_input: Option<f64>,
    pub long_output: Option<f64>,
    pub long_cache_read: Option<f64>,
    pub long_cache_write: Option<f64>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    model: String,
    #[serde(default)]
    own: bool,
    rates: Rates,
    #[serde(default)]
    same: Vec<String>,
    #[serde(default)]
    providers: BTreeMap<String, Rates>,
}

impl Row {
    fn get(&self, provider: &str) -> Option<&Rates> {
        if provider == "default" || self.same.iter().any(|same| same == provider) {
            return Some(&self.rates);
        }
        self.providers.get(provider)
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        let others = self.providers.keys();
        self.same.iter().chain(others).map(String::as_str)
    }

    /// The name of the provider in the table, and what it takes.
    fn rates(&self, provider: Option<&str>, tier: Option<&str>) -> (String, &Rates) {
        let found = provider.and_then(|provider| {
            let normal = dashed(provider);
            let known = alias(&normal);
            let suffixes: &[&str] = match tier {
                Some("flex") => &["-flex"],
                Some("priority") => &["-priority", "-fast"],
                _ => &[],
            };
            let tiers = suffixes.iter().map(|suffix| format!("{known}{suffix}"));
            let own = matches!(&*normal, "openrouter" | "or").then(|| "openrouter".to_owned());
            let names = tiers.chain(own).chain([known.to_owned(), normal.clone()]);
            for name in names {
                if let Some(rates) = self.get(&name) {
                    return Some((name, rates));
                }
            }
            let part = self
                .names()
                .find(|name| name.contains(known) || name.contains(&*normal))?;
            Some((part.to_owned(), self.get(part)?))
        });
        found.unwrap_or_else(|| ("default".into(), &self.rates))
    }
}

/// Other names of providers.
fn alias(provider: &str) -> &str {
    match provider {
        "claude" | "anthropic-claude" => "anthropic",
        "oai" | "openai-api" | "open-ai" => "openai",
        "google" | "gemini" | "google-gemini" | "google-ai" => "google-ai-studio",
        "vertex" | "vertex-ai" => "google-vertex",
        "vertex-us" => "google-vertex-us",
        "vertex-europe" => "google-vertex-europe",
        "vertex-global" => "google-vertex-global",
        "amazon" | "bedrock" | "aws" | "aws-bedrock" => "amazon-bedrock",
        "azure-openai" | "azure-ai" => "azure",
        "cohere-ai" => "cohere",
        "mistralai" | "mistral-ai" => "mistral",
        "grok" | "x-ai" | "grok-fast" | "xai-turbo" => "xai",
        "deep-seek" => "deepseek",
        "fireworks-ai" => "fireworks",
        "groq-cloud" => "groq",
        "perplexity-ai" | "pplx" => "perplexity",
        "cloudflare-workers" | "cf-workers" => "cloudflare",
        "openrouter" | "or" => "default",
        other => other,
    }
}

/// Lower case, with one `-` for everything that is no letter or digit.
fn dashed(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let parts = lower.split(|c: char| !c.is_ascii_alphanumeric());
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    parts.join("-")
}

fn bare(model: &str) -> &str {
    model.rsplit('/').next().unwrap_or(model)
}

/// The ways to write a model name: with and without its provider, and with dashes.
fn variants(model: &str) -> Vec<String> {
    let lower = model.to_lowercase();
    let short = bare(&lower).to_owned();
    let mut all = vec![dashed(&lower), dashed(&short), lower, short];
    all.retain(|name| !name.is_empty());
    all.sort();
    all.dedup();
    all
}

struct Table {
    rows: Vec<(Row, Vec<String>)>,
    own: HashMap<String, usize>,
    exact: HashMap<String, usize>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    // A test reads the file, so it is never wrong here.
    let rows: Vec<Row> = serde_json::from_str(include_str!("prices.json")).unwrap_or_default();
    let mut table = Table {
        rows: vec![],
        own: HashMap::new(),
        exact: HashMap::new(),
    };
    for row in rows {
        let names = if row.own {
            &mut table.own
        } else {
            &mut table.exact
        };
        names.insert(row.model.to_lowercase(), table.rows.len());
        let ways = variants(&row.model);
        table.rows.push((row, ways));
    }
    table
});

/// Names come from clients, so only so many are remembered.
const REMEMBERED: usize = 2_000;
static FOUND: LazyLock<Mutex<HashMap<String, Option<usize>>>> = LazyLock::new(Mutex::default);

fn search(model: &str) -> Option<usize> {
    let table = &*TABLE;
    let lower = model.to_lowercase();
    let own = table.own.get(&lower);
    let own = own.or_else(|| table.own.get(bare(&lower)));
    if let Some(&row) = own.or_else(|| table.exact.get(&lower)) {
        return Some(row);
    }
    let wanted = variants(model);
    let rows = || {
        let rows = table.rows.iter().enumerate();
        rows.filter(|(_, (row, _))| !row.own)
    };
    // The longest name of the table that is a part: `gpt-4o-2024-08-06` is a `gpt-4o`.
    let mut best: Option<(usize, usize)> = None;
    for (n, (row, ways)) in rows() {
        let is_part = |way: &&String| wanted.iter().any(|name| name.contains(way.as_str()));
        let Some(length) = ways.iter().filter(is_part).map(String::len).max() else {
            continue;
        };
        let is_better = best.is_none_or(|(old, size)| {
            let other = &table.rows[old].0.model;
            length > size || length == size && (row.model.len(), &row.model) < (other.len(), other)
        });
        if is_better {
            best = Some((n, length));
        }
    }
    // Then the first that is longer: `claude-sonnet` for `anthropic/claude-sonnet-4`.
    best.map(|(n, _)| n).or_else(|| {
        let longer = rows().filter(|(_, (_, ways))| {
            let has = |way: &String| wanted.iter().any(|name| way.contains(name.as_str()));
            ways.iter().any(has)
        });
        longer
            .min_by_key(|(_, (row, _))| &row.model)
            .map(|(n, _)| n)
    })
}

pub struct Price {
    /// Name of the model in the table.
    pub model: &'static str,
    pub provider: String,
    pub rates: &'static Rates,
    /// From a row that was added by hand.
    pub is_own: bool,
}

pub fn find(model: &str, provider: Option<&str>, tier: Option<&str>) -> Option<Price> {
    // Longer ones are no names, and would make the search slow.
    if model.is_empty() || model.len() > 300 {
        return None;
    }
    let known = {
        let found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
        found.get(model).copied()
    };
    let row = known.unwrap_or_else(|| {
        let row = search(model);
        let mut found = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
        if found.len() >= REMEMBERED {
            found.clear();
        }
        found.insert(model.to_owned(), row);
        row
    })?;
    let row = &TABLE.rows[row].0;
    let provider = provider.filter(|name| !name.is_empty() && name.len() <= 128);
    let (provider, rates) = row.rates(provider, tier);
    Some(Price {
        model: &row.model,
        provider,
        rates,
        is_own: row.own,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_can_be_read() {
        let rows: Vec<Row> = serde_json::from_str(include_str!("prices.json")).unwrap();
        assert!(rows.len() > 300);
        let models: std::collections::HashSet<_> = rows
            .iter()
            .map(|row| (row.own, row.model.to_lowercase()))
            .collect();
        assert_eq!(models.len(), rows.len(), "each model once");
        for row in &rows {
            assert!(
                row.rates.input >= 0.0 && row.rates.output >= 0.0,
                "{}",
                row.model
            );
        }
    }

    #[test]
    fn finds_models_by_other_names() {
        let model = |name: &str| find(name, None, None).map(|price| price.model);
        assert_eq!(model("gpt-4o-mini"), Some("openai/gpt-4o-mini"));
        assert_eq!(model("GPT-4o-mini"), Some("openai/gpt-4o-mini"));
        assert_eq!(model("openai/gpt-4o-mini"), Some("openai/gpt-4o-mini"));
        assert_eq!(
            model("text-embedding-3-small"),
            Some("text-embedding-3-small")
        );
        assert_eq!(
            model("x/text-embedding-3-small"),
            Some("text-embedding-3-small")
        );
        assert_eq!(model("my-own-model-of-nobody"), None);
        assert_eq!(model(""), None);
        assert_eq!(model(&"a".repeat(1000)), None);
    }

    #[test]
    fn unknown_providers_have_the_usual_price() {
        let usual = find("gpt-4o-mini", None, None).unwrap();
        let other = find("gpt-4o-mini", Some("nobody"), None).unwrap();
        assert_eq!(
            (usual.provider.as_str(), usual.rates),
            ("default", other.rates)
        );
        let openai = find("gpt-4o-mini", Some("OpenAI"), None).unwrap();
        assert_eq!(openai.provider, "openai");
    }
}
