//! What a call to a model cost, by PostHog's rules. The prices in `prices.json` are US
//! dollars per token, from the table in PostHog's repository (MIT), which comes from
//! OpenRouter. Only the usual price of a model is there, not those of single providers.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Price {
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_write_1h: Option<f64>,
    pub request: Option<f64>,
    pub web_search: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct Usage {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    pub cache_write: Option<f64>,
    pub cache_write_5m: Option<f64>,
    pub cache_write_1h: Option<f64>,
    pub reasoning: Option<f64>,
    pub web_searches: Option<f64>,
    /// `input` does not contain the cached tokens. `None`: known from the model.
    pub exclusive: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cost {
    /// `None` where the provider did not say how many tokens there were.
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub request: f64,
    pub web_search: f64,
}

struct Row {
    name: &'static str,
    variants: Vec<String>,
    price: Price,
}

static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| {
    let table: BTreeMap<&'static str, Price> =
        serde_json::from_str(include_str!("../prices.json")).unwrap_or_default();
    let rows = table.into_iter().map(|(name, price)| Row {
        name,
        variants: variants(name),
        price,
    });
    rows.collect()
});

/// The forms in which names are compared: `openai/gpt-4.1` is also `gpt-4-1`.
fn variants(model: &str) -> Vec<String> {
    let model = model.to_lowercase();
    let bare = model.rsplit('/').next().unwrap_or(&model).to_owned();
    let mut all = vec![dashed(&model), dashed(&bare), model, bare];
    all.retain(|name| !name.is_empty());
    all.sort();
    all.dedup();
    all
}

fn dashed(name: &str) -> String {
    let parts = name.split(|c: char| !c.is_ascii_alphanumeric());
    let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
    parts.join("-")
}

/// The name in the table and the price. First the same name, then the longest known name
/// inside of `model` (`gpt-4o-2030-01-01`), then the first one that contains it.
pub fn price(model: &str) -> Option<(&'static str, &'static Price)> {
    let lower = model.to_lowercase();
    let bare = lower.rsplit('/').next().unwrap_or(&lower);
    let exact = |name: &str| ROWS.iter().find(|row| row.name == name);
    if let Some(row) = exact(&lower).or_else(|| exact(bare)) {
        return Some((row.name, &row.price));
    }
    let wanted = variants(model);
    let mut best: Option<(usize, &Row)> = None;
    for row in ROWS.iter() {
        let inside = |known: &&String| wanted.iter().any(|name| name.contains(known.as_str()));
        let Some(length) = row.variants.iter().filter(inside).map(String::len).max() else {
            continue;
        };
        let better = best.is_none_or(|(longest, found)| {
            length > longest || (length == longest && row.name.len() < found.name.len())
        });
        if better {
            best = Some((length, row));
        }
    }
    let around = || {
        ROWS.iter().find(|row| {
            let known = &row.variants;
            known
                .iter()
                .any(|known| wanted.iter().any(|name| known.contains(name.as_str())))
        })
    };
    let row = best.map(|(_, row)| row).or_else(around)?;
    Some((row.name, &row.price))
}

/// Without rounding errors such as 0.30000000000000004.
pub fn rounded(dollars: f64) -> f64 {
    (dollars * 1e12).round() / 1e12
}

/// `None` if nothing is known that has a price. That is not the same as free.
pub fn cost(model: &str, provider: &str, price: &Price, usage: &Usage) -> Option<Cost> {
    let model = model.to_lowercase();
    let is_anthropic = provider.eq_ignore_ascii_case("anthropic")
        || model.contains("anthropic")
        || model.starts_with("claude");
    let of = |count: Option<f64>| count.unwrap_or(0.0);

    let split = usage.cache_write_5m.is_some() && usage.cache_write_1h.is_some();
    let written = if is_anthropic && split {
        of(usage.cache_write_5m) + of(usage.cache_write_1h)
    } else {
        of(usage.cache_write)
    };
    let read = of(usage.cache_read);
    let exclusive = usage
        .exclusive
        .unwrap_or(is_anthropic || of(usage.input) < read + of(usage.cache_write));
    let request = price.request.unwrap_or(0.0);
    let web_search = price.web_search.unwrap_or(0.0) * of(usage.web_searches);

    let counts = [
        usage.input,
        usage.cache_read,
        usage.cache_write,
        usage.cache_write_5m,
        usage.cache_write_1h,
    ];
    let input = counts.iter().any(Option::is_some).then(|| {
        let plain = if exclusive {
            of(usage.input)
        } else {
            of(usage.input) - read - written
        };
        let (read_factor, write_factor) = if is_anthropic { (0.1, 1.25) } else { (0.5, 1.0) };
        let read_price = price.cache_read.unwrap_or(price.input * read_factor);
        let write_price = price.cache_write.unwrap_or(price.input * write_factor);
        let write = if is_anthropic && split {
            write_price * of(usage.cache_write_5m)
                + price.cache_write_1h.unwrap_or(price.input * 2.0) * of(usage.cache_write_1h)
        } else {
            write_price * written
        };
        rounded(price.input * plain + read_price * read + write)
    });
    let output = (usage.output.is_some() || usage.reasoning.is_some()).then(|| {
        // Gemini counts its thoughts apart from the answer.
        let bare = model.rsplit('/').next().unwrap_or(&model);
        let apart = bare.starts_with("gemini-2.5-") || bare.starts_with("gemini-3");
        let thoughts = if apart { of(usage.reasoning) } else { 0.0 };
        rounded(price.output * (of(usage.output) + thoughts))
    });
    let known = input.is_some() || output.is_some() || request > 0.0 || web_search > 0.0;
    known.then_some(Cost {
        input,
        output,
        request: rounded(request),
        web_search: rounded(web_search),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn usage(input: f64, output: f64) -> Usage {
        Usage {
            input: Some(input),
            output: Some(output),
            ..Usage::default()
        }
    }

    #[test]
    fn finds_models_by_other_names() {
        assert!(ROWS.len() > 500);
        for (model, found) in [
            ("openai/gpt-4o-mini", "openai/gpt-4o-mini"),
            ("gpt-4o-mini", "openai/gpt-4o-mini"),
            ("GPT-4o-mini-2030-01-01", "openai/gpt-4o-mini"),
            ("text-embedding-3-small", "text-embedding-3-small"),
            ("openai/text-embedding-3-small", "text-embedding-3-small"),
        ] {
            assert_eq!(price(model).map(|(name, _)| name), Some(found), "{model}");
        }
        assert!(price("a model that nobody knows").is_none());
    }

    #[test]
    fn cached_tokens_are_in_the_input_or_not() {
        let price = Price {
            input: 1.0,
            output: 2.0,
            cache_read: Some(0.1),
            ..Price::default()
        };
        let cached = Usage {
            cache_read: Some(60.0),
            ..usage(100.0, 10.0)
        };
        let openai = cost("gpt", "openai", &price, &cached).unwrap();
        assert_eq!((openai.input, openai.output), (Some(46.0), Some(20.0)));
        let claude = cost("claude-x", "anthropic", &price, &cached).unwrap();
        assert_eq!(claude.input, Some(106.0));
        let written = Usage {
            cache_write_5m: Some(10.0),
            cache_write_1h: Some(10.0),
            ..usage(0.0, 0.0)
        };
        let claude = cost("claude-x", "anthropic", &price, &written).unwrap();
        assert_eq!(claude.input, Some(32.5));
    }

    #[test]
    fn unknown_is_not_free() {
        let price = Price {
            input: 1.0,
            output: 2.0,
            ..Price::default()
        };
        assert_eq!(cost("gpt", "", &price, &Usage::default()), None);
        let half = Usage {
            input: Some(5.0),
            ..Usage::default()
        };
        let half = cost("gpt", "", &price, &half).unwrap();
        assert_eq!((half.input, half.output), (Some(5.0), None));
    }

    #[test]
    fn thoughts_of_gemini() {
        let price = Price {
            output: 1.0,
            ..Price::default()
        };
        let thinking = Usage {
            reasoning: Some(5.0),
            ..usage(0.0, 10.0)
        };
        let output = |model| cost(model, "", &price, &thinking).unwrap().output;
        assert_eq!(output("google/gemini-2.5-pro"), Some(15.0));
        assert_eq!(output("o3"), Some(10.0));
    }
}
