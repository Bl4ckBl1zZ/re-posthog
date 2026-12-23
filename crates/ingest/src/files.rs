//! Files that a crash leaves either as they were or complete.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// What a file is called until it is complete.
pub const NEW: &str = "new";

/// Directories whose own names are durable.
static KNOWN: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// Returns once the file is durable under its name. Only this user can read it, since
/// it holds events.
pub fn write(path: &Path, parts: &[&[u8]]) -> std::io::Result<()> {
    let directory = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(directory)?;
    let new = path.with_extension(NEW);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    for part in parts {
        file.write_all(part)?;
    }
    file.sync_all()?;
    std::fs::rename(&new, path)?;
    sync(directory)?;
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_default();
    if !known.contains(directory) {
        // Its own name, and that of the directory around it. Also if it exists: whoever
        // made it may have failed before this.
        for above in directory.ancestors().skip(1).take(2) {
            if !above.as_os_str().is_empty() {
                sync(above)?;
            }
        }
        known.insert(directory.to_owned());
    }
    Ok(())
}

/// Makes the names in a directory durable.
pub fn sync(directory: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        std::fs::File::open(directory)?.sync_all()?;
    }
    Ok(())
}
