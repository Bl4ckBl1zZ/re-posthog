//! Shared types and the contracts between modules.
//!
//! The `testing` feature adds a fake for each contract, and checks that every
//! real implementation has to pass.

pub mod log;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
