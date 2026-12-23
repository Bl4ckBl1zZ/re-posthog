//! A test that is skipped must be named in docs/testing.md, with what runs it instead.

use std::path::Path;
use std::process::Command;

#[test]
fn skipped_tests_are_in_the_table() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or(Path::new("."));
    let mut check = Command::new("bash");
    let check = check
        .args(["tools/test/skipped", "list"])
        .current_dir(root)
        .output();
    let check = check.expect("bash starts");
    let said = String::from_utf8_lossy(&check.stdout);
    let error = String::from_utf8_lossy(&check.stderr);
    assert!(check.status.success(), "{said}{error}");
}
