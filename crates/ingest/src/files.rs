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
    prepare(directory)?;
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
    sync(directory)
}

/// Creates a directory durably, once for each process. The one around it has to be.
/// Whoever made it before may have failed to store its name, and then the kernel goes on
/// showing it, but does not write it again. So one that is empty is made anew, and nothing
/// is put into one before its name is stored.
pub fn prepare(directory: &Path) -> std::io::Result<()> {
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_default();
    if known.contains(directory) && directory.exists() {
        return Ok(());
    }
    // Fails if there is something in it, or if another disk begins there.
    let _ = std::fs::remove_dir(directory);
    std::fs::create_dir_all(directory)?;
    if let Some(above) = directory
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        sync(above)?;
    }
    known.insert(directory.to_owned());
    Ok(())
}

/// Makes the names in a directory durable.
pub fn sync(directory: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        std::fs::File::open(directory)?.sync_all()?;
    }
    Ok(())
}
