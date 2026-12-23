//! Files that a crash leaves either as they were or complete.

use std::io::Write;
use std::path::Path;

/// What a file is called until it is complete.
pub const NEW: &str = "new";

/// Returns once the file is durable under its name. Only this user can read it, since
/// it holds events.
pub fn write(path: &Path, parts: &[&[u8]]) -> std::io::Result<()> {
    let directory = path.parent().unwrap_or(Path::new("."));
    let is_new = !directory.exists();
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
    if is_new {
        // Its own name, and that of the directory around it.
        for above in directory.ancestors().skip(1).take(2) {
            if !above.as_os_str().is_empty() {
                sync(above)?;
            }
        }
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
