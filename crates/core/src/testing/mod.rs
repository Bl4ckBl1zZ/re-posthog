//! Fakes and contract checks. Not part of the product.
// Everything here is for tests, which may panic.
#![allow(clippy::unwrap_used)]

mod log;
mod log_contract;

pub use log::MemoryLog;
pub use log_contract::check_log_contract;
