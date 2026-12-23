//! Tests of `app_migrate::convert`. See `src/convert/README.md` for what is proved how.
#![allow(clippy::unwrap_used)]

mod flags;
mod looks;
mod oracle;
mod random;
mod schema;
mod strict;
mod tables;

use app_migrate::convert::{Conversion, NoteKind};
use serde_json::Value;

/// The paths of all notes of one kind.
fn paths(conversion: &Conversion, kind: NoteKind) -> Vec<&str> {
    let of_kind = conversion.notes.iter().filter(|n| n.kind == kind);
    of_kind.map(|n| n.path.as_str()).collect()
}

fn load(text: &str) -> Vec<Value> {
    let file: Value = serde_json::from_str(text).unwrap();
    file["pairs"].as_array().unwrap().clone()
}
