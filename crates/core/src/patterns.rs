//! Regular expressions that people write into rules, which are applied to data as it arrives.
//! A short one can take a megabyte once it is compiled, so everything is counted: how many a
//! rule has, and the memory of all rules of a project, when one is saved and when they are
//! loaded.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex as Lock, PoisonError};
use std::time::{Duration, Instant};

use regex_automata::meta::{self, Regex};
use regex_automata::util::syntax;
use tokio::sync::{Mutex, MutexGuard};

use crate::ids::TeamId;

/// In one rule.
pub const MAX_PATTERNS: usize = 100;
/// Bytes of JSON in one rule.
pub const MAX_RULE: usize = 100_000;
/// The same as Postgres writes it, with spaces.
pub const MAX_STORED: i32 = 2 * MAX_RULE as i32;
/// Bytes for all rules of a project, with what they need while they are used.
pub const MAX_PROJECT: usize = 32 << 20;
/// Of one compiled pattern, as PostHog has it.
const MAX_PATTERN: usize = 1 << 20;
/// What a pattern keeps while it is used.
const CACHE: usize = 64 << 10;
/// A short value in a list takes about so many times its bytes in JSON.
const PER_BYTE: usize = 20;

const TOO_LARGE: &str = "This regular expression is too large.";
const OVER: &str = "The rules of this project together need too much memory. Use fewer or \
    shorter regular expressions, or delete rules.";

/// Why a rule does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeftOut {
    /// It is broken, or too large by itself.
    Unreadable,
    /// All rules of the project together take too much memory.
    NoMemory,
    /// One before it does nothing, which could have protected something from this one.
    After,
}

#[derive(Debug, Clone)]
pub struct Pattern(Regex);

impl Pattern {
    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text)
    }
}

/// What the rules of one project may still take. The errors are for whoever writes a rule.
/// Once something did not fit, nothing does: so a rule that is left out costs no more.
#[derive(Debug)]
pub struct Budget {
    left: usize,
    in_rule: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            left: MAX_PROJECT,
            in_rule: 0,
        }
    }
}

impl Budget {
    /// Begins a rule with so many bytes of JSON.
    pub fn rule(&mut self, bytes: usize) -> Result<(), String> {
        self.in_rule = 0;
        if bytes > MAX_RULE {
            return Err(format!("A rule can have at most {MAX_RULE} bytes."));
        }
        self.take(bytes * PER_BYTE)
    }

    /// `is_loose`: any case, and `.` is also the end of a line.
    pub fn pattern(&mut self, text: &str, is_loose: bool) -> Result<Pattern, String> {
        self.in_rule += 1;
        if self.in_rule > MAX_PATTERNS {
            let detail = format!("A rule can have at most {MAX_PATTERNS} regular expressions.");
            return Err(detail);
        }
        self.take(CACHE)?;
        // Compiling takes no more than what is left either.
        let limit = self.left.min(MAX_PATTERN);
        let config = meta::Config::new()
            .nfa_size_limit(Some(limit))
            .hybrid_cache_capacity(CACHE)
            // These would take more than what is counted, and only for short texts.
            .onepass(false)
            .backtrack(false);
        let syntax = syntax::Config::new()
            .case_insensitive(is_loose)
            .dot_matches_new_line(is_loose);
        let built = meta::Builder::new()
            .configure(config)
            .syntax(syntax)
            .build(text);
        match built {
            // Half for what a search keeps for each state.
            Ok(regex) => {
                self.take(regex.memory_usage() * 3 / 2)?;
                Ok(Pattern(regex))
            }
            Err(error) if error.size_limit().is_some() => {
                // The attempt took as much.
                self.take(limit)?;
                let is_large = limit == MAX_PATTERN;
                let detail = if is_large { TOO_LARGE } else { OVER };
                Err(detail.to_owned())
            }
            Err(_) => Err("This is not a valid regular expression.".to_owned()),
        }
    }

    fn take(&mut self, bytes: usize) -> Result<(), String> {
        let left = self.left.checked_sub(bytes);
        self.left = left.unwrap_or(0);
        left.map(|_| ()).ok_or_else(|| OVER.to_owned())
    }

    /// Why the last rule did not work.
    pub fn why(&self) -> LeftOut {
        match self.left {
            0 => LeftOut::NoMemory,
            _ => LeftOut::Unreadable,
        }
    }

    pub fn used(&self) -> usize {
        MAX_PROJECT - self.left
    }
}

/// To be held while a rule is checked together with the others of its project, so that many
/// requests at once take no more memory than one.
pub async fn one_at_a_time() -> MutexGuard<'static, ()> {
    static CHECK: Mutex<()> = Mutex::const_new(());
    CHECK.lock().await
}

/// Says that rules do nothing, at most once an hour for each project.
pub fn warn_left_out(kind: &'static str, team: TeamId, count: usize) {
    static LAST: LazyLock<Lock<HashMap<(&str, TeamId), Instant>>> = LazyLock::new(Lock::default);
    if count == 0 {
        return;
    }
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    let is_new = last
        .get(&(kind, team))
        .is_none_or(|last| now - *last > Duration::from_secs(3600));
    if is_new {
        last.insert((kind, team), now);
        tracing::warn!(
            team = team.0,
            count,
            "rules for {kind} do nothing: they cannot be read, or need too much memory together"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_and_a_project_have_a_limit() {
        let mut budget = Budget::default();
        budget.rule(100).unwrap();
        for _ in 0..MAX_PATTERNS {
            budget.pattern("^/health", false).unwrap();
        }
        assert!(budget.pattern("^/health", false).is_err());
        assert_eq!(budget.why(), LeftOut::Unreadable);
        budget.rule(100).unwrap();
        assert!(budget.rule(MAX_RULE + 1).is_err());
        assert_eq!(budget.why(), LeftOut::Unreadable);

        let mut budget = Budget::default();
        let fit = (0..1000).take_while(|_| {
            budget.rule(100).unwrap_or_default();
            budget.pattern(r"\w{20}", false).is_ok()
        });
        assert!((10..30).contains(&fit.count()));
        assert_eq!(budget.why(), LeftOut::NoMemory);
        assert!(budget.pattern("a", false).is_err());
        assert!(budget.rule(1).is_err());
    }

    /// As many as a project of PostHog has.
    #[test]
    fn usual_rules_fit() {
        let mut budget = Budget::default();
        for _ in 0..200 {
            budget.rule(400).unwrap();
            budget
                .pattern(r"(?i)^https?://[^/]+/api/v[0-9]+/.*$", false)
                .unwrap();
        }
    }

    #[test]
    fn what_is_counted_is_what_it_takes() {
        let text = "/api/žlutý kůň/42 ".repeat(5000);
        for pattern in [r"\w{20}", r"\w+@\w+", ".{200}z", "(a|b)*c[ab]{12}", r"\d+"] {
            let mut budget = Budget::default();
            let pattern = budget.pattern(pattern, true).unwrap();
            let mut cache = pattern.0.create_cache();
            // Short texts can be searched in another way.
            for text in ["/api/kůň/42", &text[..100], &text] {
                let input = regex_automata::Input::new(text).earliest(true);
                pattern.0.search_half_with(&mut cache, &input);
            }
            let taken = pattern.0.memory_usage() + cache.memory_usage();
            assert!(taken <= budget.used(), "{taken} of {}", budget.used());
        }
    }

    #[test]
    fn like_the_usual_ones() {
        let mut budget = Budget::default();
        assert!(budget.pattern("(", false).is_err());
        assert!(budget.pattern(r"\w{250}", false).is_err());
        assert!(!budget.pattern("a.b", false).unwrap().is_match("A\nb"));
        assert!(budget.pattern("a.b", true).unwrap().is_match("A\nb"));
        assert_eq!(budget.why(), LeftOut::Unreadable);
    }
}
