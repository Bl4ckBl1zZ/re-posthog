//! Migration from an existing PostHog. The rules are in `docs/compat/migration`.
//!
//! - [`config`]: settings of the source and limits. [`secret`]: what must not be shown.
//! - [`source`]: connections that can only read, limits for load, paging.
//! - [`schema`]: what the source really has.
//! - [`crypto`], [`hashes`]: values that PostHog stores encrypted or hashed.
//! - [`progress`], [`report`]: units that can be resumed, findings, output.
//! - [`check`]: `migrate check`.
//! - [`convert`]: stored insights, dashboards, cohorts, actions and flags in our format.

pub mod check;
pub mod cli;
pub mod config;
pub mod convert;
pub mod crypto;
pub mod hashes;
pub mod progress;
pub mod report;
pub mod schema;
pub mod secret;
pub mod source;

pub use cli::cli;
