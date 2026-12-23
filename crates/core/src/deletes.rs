//! Deleting rows in ClickHouse so that they are really gone.
//!
//! ClickHouse 26.8 can lose a `DELETE FROM` or `ALTER TABLE … UPDATE` that it gets at the
//! same time as another one for the same table: the rows stay as they are, although
//! `system.mutations` says that it is done. So nobody may take one for done without
//! looking. `docs/operations.md` has more, and how to see if a new version still does it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::clickhouse::{ClickHouse, Error, Statement};

const ATTEMPTS: usize = 10;

/// One lock for each table.
pub(crate) type Locks = Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>;

impl ClickHouse {
    /// Deletes the rows of `table` that match, and returns once none is left. Returns if
    /// there were any.
    ///
    /// `values` adds the parameters of `condition`. The condition must not match rows that
    /// are still being added, or this cannot end and fails. Deletes of this process in the
    /// same table wait for each other, which is no slower: each one makes ClickHouse look
    /// at the whole table. If it is dropped, ClickHouse goes on with the delete.
    pub async fn delete_rows(
        &self,
        table: &str,
        condition: &str,
        timeout: Duration,
        values: impl for<'a> Fn(Statement<'a>) -> Statement<'a> + Send + Sync,
    ) -> Result<bool, Error> {
        self.delete_rows_until(table, condition, condition, timeout, values)
            .await
    }

    /// The same for a `condition` that also matches rows that are still being added, and that
    /// may stay. It is done when no row matches `gone`, which has to leave those out.
    pub async fn delete_rows_until(
        &self,
        table: &str,
        condition: &str,
        gone: &str,
        timeout: Duration,
        values: impl for<'a> Fn(Statement<'a>) -> Statement<'a> + Send + Sync,
    ) -> Result<bool, Error> {
        let statement = |sql: String| values(self.statement(sql)).timeout(timeout);
        let lock = {
            let mut locks = self
                .deletes()
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            locks.entry(table.to_owned()).or_default().clone()
        };
        let mut alone = None;
        for attempt in 0..=ATTEMPTS {
            // First of all: a delete costs a lot, also if nothing matches.
            let left = if attempt == 0 { condition } else { gone };
            let left = statement(format!("SELECT 1 FROM {table} WHERE {left} LIMIT 1"))
                .setting("use_query_condition_cache", 0)
                .execute()
                .await?;
            if left.is_empty() {
                return Ok(attempt > 0);
            }
            if attempt == ATTEMPTS {
                break;
            }
            if attempt > 0 {
                tracing::warn!(table, attempt, "rows are left after a delete, trying again");
            }
            if alone.is_none() {
                alone = Some(lock.lock().await);
            }
            statement(format!("DELETE FROM {table} WHERE {condition}"))
                .setting("lightweight_deletes_sync", 1)
                .execute()
                .await?;
        }
        Err(Error::NotDeleted)
    }
}
