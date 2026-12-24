//! Migration from an existing PostHog. The rules are in `docs/compat/migration`.
//!
//! - [`config`]: settings of the source and limits. [`secret`]: what must not be shown.
//! - [`source`]: connections that can only read, limits for load, paging.
//! - [`schema`]: what the source really has.
//! - [`crypto`], [`hashes`]: values that PostHog stores encrypted or hashed.
//! - [`progress`], [`report`]: units that can be resumed, findings, output.
//! - [`check`]: `migrate check`. [`counts`]: its report without anything personal.
//! - [`copy`], [`verify`], [`cutover`]: the commands of these names.
//! - [`history`]: `migrate copy --events`, `--recordings` and `migrate verify --events`.
//! - [`convert`]: stored insights, dashboards, cohorts, actions and flags in our format.

pub mod check;
pub mod cli;
pub mod config;
pub mod convert;
pub mod copy;
pub mod counts;
pub mod crypto;
pub mod cutover;
pub mod hashes;
pub mod history;
pub mod left_out;
pub mod progress;
pub mod report;
pub mod rollback;
pub mod schema;
pub mod secret;
pub mod source;
pub mod verify;

pub use cli::cli;
