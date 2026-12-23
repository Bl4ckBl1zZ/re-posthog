//! Fakes and contract checks. Not part of the product.
// Everything here is for tests, which may panic.
#![allow(clippy::unwrap_used, clippy::missing_panics_doc)]

mod fakes;
mod log;
mod log_contract;
mod person_contract;
mod persons;
mod trap;

pub use fakes::{
    FakeAuth, FakeGeoIp, FakeQueries, FakeTeams, MemoryBlobs, RecordedJobs, context, context_with,
    new_team, own_organization, seed, team, teams,
};
pub use log::MemoryLog;
pub use log_contract::{assert_token, check_log_contract};
pub use person_contract::check_person_store_contract;
pub use persons::MemoryPersons;
pub use trap::Trap;
