//! Accounts and access over HTTP, on the lane's Postgres.
// The exemption for tests does not reach helper functions.
#![allow(clippy::unwrap_used)]

mod access;
mod deletion;
mod endpoints;
mod faults;
mod keys;
mod login;
mod oauth;
mod organizations;
mod own;
mod recheck;
mod review;
mod settings;
mod support;
mod teams;
