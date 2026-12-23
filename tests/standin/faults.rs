//! Faults that the tools must find. `FAULTS=lose=10000,status_429`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use anyhow::{Context, Result, bail};

#[derive(Default)]
pub struct Faults {
    /// Drops one stored event in this many.
    pub lose: Option<u64>,
    /// Stores this event, by its number, a second time. The copy gets another
    /// day, because equal rows are collapsed by the table and would be harmless.
    pub twice: Option<u64>,
    /// Acknowledges at once and writes half a second later: `kill -9` loses events.
    pub ack_before_store: bool,
    /// Writes, but never calls fsync: only a power cut loses events.
    pub ack_before_fsync: bool,
    /// Answers 429 where 503 is right.
    pub status_429: bool,
    /// This user gets the opposite of every on/off flag, and no variant.
    pub wrong_flag: Option<String>,
    /// Bytes that are never freed, per event.
    pub leak: Option<u64>,
    /// Accepts any query and answers an empty list. Shows that a checker without
    /// data does not pass.
    pub empty_query: bool,
    /// Asks Postgres before it stores, and stores also without an answer: nothing is lost,
    /// but all wait while Postgres is away.
    pub wait_for_postgres: bool,
    seen: AtomicU64,
    leaked: Mutex<Vec<Vec<u8>>>,
}

impl Faults {
    pub fn parse(text: &str) -> Result<Self> {
        let mut faults = Self::default();
        for part in text.split(',').filter(|part| !part.is_empty()) {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            let number = || {
                value
                    .parse::<u64>()
                    .with_context(|| format!("{name} wants a number"))
            };
            match name {
                "lose" => faults.lose = Some(number()?.max(1)),
                "twice" => faults.twice = Some(number()?),
                "ack_before_store" => faults.ack_before_store = true,
                "ack_before_fsync" => faults.ack_before_fsync = true,
                "status_429" => faults.status_429 = true,
                "wrong_flag" => faults.wrong_flag = Some(value.to_owned()),
                "leak" => faults.leak = Some(number()?),
                "empty_query" => faults.empty_query = true,
                "wait_for_postgres" => faults.wait_for_postgres = true,
                _ => bail!("unknown fault {name}"),
            }
        }
        Ok(faults)
    }

    /// How often to store an event: 1 without a fault. Those of the load generator have a
    /// number, so it is the same one in every run, also if it comes twice. Others are
    /// counted as they arrive.
    pub fn copies(&self, number: Option<u64>) -> u32 {
        let number = number.unwrap_or_else(|| self.seen.fetch_add(1, Relaxed));
        if self.lose.is_some_and(|every| number % every == every / 2) {
            return 0;
        }
        if self.twice == Some(number) { 2 } else { 1 }
    }

    pub fn leak(&self, events: usize) {
        let Some(bytes) = self.leak else { return };
        // Not zeroes: untouched pages would not count as used memory.
        let block = vec![1u8; bytes as usize * events];
        if let Ok(mut all) = self.leaked.lock() {
            all.push(block);
        }
    }
}
