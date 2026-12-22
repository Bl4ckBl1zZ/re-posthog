//! The log on a real disk.
#![allow(clippy::unwrap_used)]

use app_capture::disk_log::{Config, DiskLog};
use app_core::testing::check_log_contract;

#[tokio::test(flavor = "multi_thread")]
async fn meets_the_contract() {
    let dir = tempfile::tempdir().unwrap();
    check_log_contract(async || DiskLog::open(Config::new(dir.path(), 20 << 30)).await).await;
}
