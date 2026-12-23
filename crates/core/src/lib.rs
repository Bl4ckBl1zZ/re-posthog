//! Shared types and the contracts between modules.
//!
//! The `testing` feature adds a fake for each contract, and checks that every
//! real implementation has to pass.

pub mod activity;
pub mod auth;
pub mod blob;
pub mod clickhouse;
pub mod client;
pub mod config;
pub mod context;
pub mod csv;
mod deletes;
pub mod error;
pub mod event;
pub mod event_filter;
pub mod geoip;
pub mod http;
pub mod ids;
pub mod jobs;
pub mod json;
pub mod live;
pub mod log;
pub mod mail;
pub mod migration;
pub mod network;
pub mod outgoing;
pub mod password;
pub mod patterns;
pub mod persons;
pub mod query;
pub mod schema;
pub mod secrets;
pub mod sharing;
pub mod teams;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
