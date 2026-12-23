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
    know(directory)
}

/// Makes the name of the directory itself durable, once for each process. Whoever made it
/// may have failed to, and then the kernel goes on showing the name, but does not write it
/// again unless it changes.
fn know(directory: &Path) -> std::io::Result<()> {
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_default();
    if known.contains(directory) {
        return Ok(());
    }
    let other = again(directory);
    std::fs::rename(directory, &other)?;
    std::fs::rename(&other, directory)?;
    if let Some(above) = directory
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    {
        sync(above)?;
    }
    known.insert(directory.to_owned());
    Ok(())
}

/// What a directory is called while its name is changed and put back.
fn again(directory: &Path) -> PathBuf {
    let mut name = directory.as_os_str().to_owned();
    name.push(".again");
    name.into()
}

/// Creates a directory durably. The one around it has to be. Puts back what a crash left
/// under another name.
pub fn prepare(directory: &Path) -> std::io::Result<()> {
    if !directory.exists() && again(directory).exists() {
        std::fs::rename(again(directory), directory)?;
    }
    std::fs::create_dir_all(directory)?;
    know(directory)
}

/// Makes the names in a directory durable.
pub fn sync(directory: &Path) -> std::io::Result<()> {
    if cfg!(unix) {
        std::fs::File::open(directory)?.sync_all()?;
    }
    Ok(())
}
