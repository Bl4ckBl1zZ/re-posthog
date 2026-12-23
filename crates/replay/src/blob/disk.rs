use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::ops::Range;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use app_core::blob::{BlobError, BlobStore, validate_key};
use async_trait::async_trait;
use bytes::Bytes;
use uuid::Uuid;

/// Start of the names of unfinished files, which are directly in the root. Backups
/// leave them out by this name.
const UNFINISHED: &str = ".tmp-";
/// Start of the names of notes, each of which exists until directories that were just made
/// are on the disk under their names.
const MADE: &str = ".tmp-made-";
const UNFINISHED_AGE: Duration = Duration::from_secs(24 * 3600);

/// One file per key below a directory. A key cannot be the parent of another one.
#[derive(Clone)]
pub struct DiskBlobs {
    root: PathBuf,
    names: Arc<Names>,
}

/// Makes the names in directories durable. Files are written side by side, and the disk
/// reports an error only to the first one who asks, although it can have lost the names
/// of others too. So one asks at a time, and after an error nobody is told that a file
/// is stored until the store is opened again. Whoever wrote it keeps the data and tries
/// again.
#[derive(Default)]
struct Names {
    failed: Mutex<Option<String>>,
    /// Locked by everyone who uses the files. Alone, one may rename directories.
    users: Mutex<Option<File>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ending of a directory while its name is changed and put back.
const AGAIN: &str = ".again";

/// The kernel goes on showing a name that it could not store, and a later sync does not
/// write it. Changing it does.
fn renew_name(path: &Path) -> io::Result<()> {
    let mut other = path.as_os_str().to_owned();
    other.push(AGAIN);
    fs::rename(path, &other)?;
    fs::rename(&other, path)
}

fn make_note(root: &Path) -> io::Result<PathBuf> {
    let note = root.join(format!("{MADE}{}", Uuid::new_v4()));
    File::create_new(&note)?;
    Ok(note)
}

/// All directories below this one. Files that are not in them safely were never
/// reported as stored.
fn renew_directories(directory: &Path) -> io::Result<()> {
    let mut paths = vec![];
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            paths.push(entry.path());
        }
    }
    for path in &mut paths {
        // A crash left it.
        if path
            .extension()
            .is_some_and(|extension| extension == "again")
        {
            let name = path.with_extension("");
            if name.exists() {
                let message = format!("both {name:?} and {path:?} exist");
                return Err(io::Error::new(ErrorKind::AlreadyExists, message));
            }
            fs::rename(&*path, &name)?;
            *path = name;
        }
        renew_name(path)?;
        renew_directories(path)?;
    }
    sync_directory(directory)
}

fn give_up(failed: &mut Option<String>, what: &str, error: &io::Error) -> io::Error {
    let why = format!(
        "no more files are stored until a restart, since the disk failed to {what}: {error}"
    );
    tracing::error!("{why}");
    *failed = Some(why.clone());
    io::Error::other(why)
}

impl Names {
    fn fail(&self, why: String) {
        *lock(&self.failed) = Some(why);
    }

    fn work(&self) {
        *lock(&self.failed) = None;
    }

    /// The server ends when it sees this, and checks everything as it starts again.
    fn give_up(&self, what: &str, error: &io::Error) -> io::Error {
        give_up(&mut lock(&self.failed), what, error)
    }

    /// Makes sure that the names of all directories are on the disk. Renames them only if
    /// somebody made some and did not get to the end, since others may look at them.
    fn renew(&self, root: &Path) -> io::Result<()> {
        let mut users = lock(&self.users);
        let file = match users.take() {
            Some(file) => file,
            None => File::open(root)?,
        };
        if file.try_lock().is_ok() {
            let mut notes = vec![];
            for entry in fs::read_dir(root)? {
                let entry = entry?;
                if entry.file_name().to_string_lossy().starts_with(MADE) {
                    notes.push(entry.path());
                }
            }
            if !notes.is_empty() {
                // One that is on the disk itself: a crash in between leaves names that
                // have to be put back.
                let note = make_note(root)?;
                sync_directory(root)?;
                renew_directories(root)?;
                for note in notes.iter().chain([&note]) {
                    fs::remove_file(note)?;
                }
            }
            sync_directory(root)?;
        } else {
            tracing::warn!("another program uses the files of recordings");
            sync_directory(root)?;
        }
        if let Some(parent) = root.parent() {
            sync_directory(parent)?;
        }
        file.lock_shared()?;
        *users = Some(file);
        Ok(())
    }

    fn sync<'a>(
        &self,
        directories: impl Iterator<Item = &'a Path>,
        sync: impl Fn(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut failed = lock(&self.failed);
        if let Some(why) = &*failed {
            return Err(io::Error::other(why.clone()));
        }
        for directory in directories {
            if let Err(error) = sync(directory) {
                return Err(give_up(&mut failed, "sync a directory", &error));
            }
        }
        Ok(())
    }
}

impl DiskBlobs {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let this = Self::later(root);
        this.prepare()?;
        Ok(this)
    }

    /// Stores nothing until `reopen`.
    pub fn later(root: impl Into<PathBuf>) -> Self {
        let names = Names::default();
        names.fail("the store is not open yet".into());
        Self {
            root: root.into(),
            names: Arc::new(names),
        }
    }

    fn prepare(&self) -> io::Result<()> {
        let root = &self.root;
        // An attempt before this may have made it and failed to store its name. Fails if
        // there is something in it, or if another disk begins here.
        if fs::remove_dir(root).is_ok() {
            *lock(&self.names.users) = None;
        }
        fs::create_dir_all(root)?;
        // What a crash left. Another process may be writing newer ones.
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with(UNFINISHED) || name.starts_with(MADE) {
                continue;
            }
            let modified = entry.metadata()?.modified()?;
            let age = SystemTime::now().duration_since(modified);
            if age.is_ok_and(|age| age > UNFINISHED_AGE) {
                fs::remove_file(entry.path())?;
            }
        }
        self.names.renew(root)?;
        self.names.work();
        Ok(())
    }

    /// Runs blocking work. If the caller goes away, the work still ends.
    async fn run<T: Send + 'static>(
        &self,
        key: &str,
        work: impl FnOnce(&Path, &str) -> io::Result<T> + Send + 'static,
    ) -> Result<T, BlobError> {
        let (root, key) = (self.root.clone(), key.to_owned());
        let result = tokio::task::spawn_blocking(move || work(&root, &key)).await;
        let result = result.map_err(|error| BlobError::Storage(error.to_string()))?;
        result.map_err(|error| match error.kind() {
            ErrorKind::NotFound => BlobError::NotFound,
            _ => BlobError::Storage(error.to_string()),
        })
    }
}

fn check_key(key: &str) -> Result<(), BlobError> {
    if key.starts_with(UNFINISHED) {
        return Err(BlobError::InvalidKey);
    }
    validate_key(key)
}

fn sync_directory(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

fn put(root: &Path, names: &Names, key: &str, data: &[u8]) -> io::Result<()> {
    let unfinished = root.join(format!("{UNFINISHED}{}", Uuid::new_v4()));
    let target = root.join(key);
    let write = || {
        let mut file = File::create_new(&unfinished)?;
        file.write_all(data)?;
        file.sync_all()?;
        let parent = target.parent().unwrap_or(root);
        let note = (!parent.exists()).then(|| make_note(root)).transpose()?;
        fs::create_dir_all(parent)?;
        fs::rename(&unfinished, &target)?;
        // Every level, also those that exist: whoever made them may have crashed
        // before syncing.
        let levels = parent.ancestors();
        let levels = levels.take_while(|directory| directory.starts_with(root));
        names.sync(levels, sync_directory)?;
        // If the disk goes away during a sync, the kernel can say that the sync worked,
        // although nothing was stored. Every later change fails then.
        file.set_modified(SystemTime::now())
            .map_err(|error| names.give_up("change a file", &error))?;
        if let Some(note) = note {
            // If it stays, the next start does more than it has to.
            let _ = fs::remove_file(note);
        }
        Ok(())
    };
    let result = write();
    if result.is_err() {
        // Fails if the rename worked. Then the file stays, whole but unconfirmed.
        let _ = fs::remove_file(&unfinished);
    }
    result
}

fn get(root: &Path, key: &str, range: &Range<u64>) -> io::Result<Bytes> {
    let file = File::open(root.join(key))?;
    let metadata = file.metadata()?;
    if metadata.is_dir() {
        return Err(ErrorKind::NotFound.into());
    }
    if range.start > range.end || range.end > metadata.len() {
        return Err(io::Error::other("range is outside the file"));
    }
    let length = usize::try_from(range.end - range.start).map_err(io::Error::other)?;
    let mut data = vec![0; length];
    file.read_exact_at(&mut data, range.start)?;
    Ok(data.into())
}

fn delete(root: &Path, key: &str) -> io::Result<()> {
    match fs::remove_file(root.join(key)) {
        // Not a directory: a parent of the key is a file.
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Ok(())
        }
        result => result,
    }
}

struct Listing<'a> {
    prefix: &'a str,
    after: &'a str,
    limit: usize,
    keys: Vec<String>,
}

impl Listing<'_> {
    /// `path` is the key of the directory with a slash, or empty for the root.
    fn walk(&mut self, directory: &Path, path: &str) -> io::Result<()> {
        let mut names = vec![];
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let mut key = format!("{path}{name}");
            if check_key(&key).is_err() {
                continue;
            }
            let is_directory = entry.file_type()?.is_dir();
            if is_directory {
                // Also makes the order that of whole keys: `a-b` is before `a/b`.
                key.push('/');
            }
            names.push((key, is_directory));
        }
        names.sort_unstable();
        for (key, is_directory) in names {
            if self.keys.len() >= self.limit {
                break;
            }
            if !is_directory {
                if key.starts_with(self.prefix) && key.as_str() > self.after {
                    self.keys.push(key);
                }
                continue;
            }
            let may_match = key.starts_with(self.prefix) || self.prefix.starts_with(&key);
            let passed = key.as_str() < self.after && !self.after.starts_with(&key);
            if may_match && !passed {
                match self.walk(&directory.join(&key[path.len()..]), &key) {
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    result => result?,
                }
            }
        }
        Ok(())
    }
}

#[async_trait]
impl BlobStore for DiskBlobs {
    async fn put(&self, key: &str, data: Bytes) -> Result<(), BlobError> {
        check_key(key)?;
        let names = self.names.clone();
        self.run(key, move |root, key| put(root, &names, key, &data))
            .await
    }

    async fn get(&self, key: &str, range: Range<u64>) -> Result<Bytes, BlobError> {
        check_key(key)?;
        self.run(key, move |root, key| get(root, key, &range)).await
    }

    async fn size(&self, key: &str) -> Result<u64, BlobError> {
        check_key(key)?;
        let size = |root: &Path, key: &str| {
            let metadata = fs::metadata(root.join(key))?;
            if metadata.is_dir() {
                return Err(ErrorKind::NotFound.into());
            }
            Ok(metadata.len())
        };
        self.run(key, size).await
    }

    async fn delete(&self, key: &str) -> Result<(), BlobError> {
        check_key(key)?;
        self.run(key, delete).await
    }

    async fn list(
        &self,
        prefix: &str,
        after: &str,
        limit: usize,
    ) -> Result<Vec<String>, BlobError> {
        let after = after.to_owned();
        self.run(prefix, move |root, prefix| {
            let mut listing = Listing {
                prefix,
                after: &after,
                limit,
                keys: vec![],
            };
            listing.walk(root, "")?;
            Ok(listing.keys)
        })
        .await
    }

    fn failure(&self) -> Option<String> {
        lock(&self.names.failed).clone()
    }

    async fn reopen(&self) -> Result<(), BlobError> {
        let this = self.clone();
        let result = tokio::task::spawn_blocking(move || this.prepare()).await;
        let result = result.map_err(io::Error::other).flatten();
        result.map_err(|error| BlobError::Storage(error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn meets_the_contract() {
        let directory = tempfile::tempdir().unwrap();
        let open = || DiskBlobs::open(directory.path().join("blobs")).unwrap();
        crate::blob::contract::check(&open()).await;
        // The same directory opened again has the same files.
        assert_eq!(open().list("", "", 10).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn nothing_counts_as_stored_after_a_failed_sync() {
        let directory = tempfile::tempdir().unwrap();
        let open = || DiskBlobs::open(directory.path()).unwrap();
        let blobs = open();
        blobs.put("a/1", Bytes::from("x")).await.unwrap();
        // Another one gets the error of the disk.
        let error = |_: &Path| Err(io::Error::from_raw_os_error(5));
        let paths = || std::iter::once(directory.path());
        assert!(blobs.names.sync(paths(), error).is_err());
        assert!(blobs.names.sync(paths(), |_| Ok(())).is_err());
        assert!(blobs.clone().put("a/2", Bytes::from("y")).await.is_err());
        assert_eq!(blobs.get("a/1", 0..1).await.unwrap(), "x");
        open().put("a/2", Bytes::from("y")).await.unwrap();
        assert!(blobs.failure().is_some());
        blobs.reopen().await.unwrap();
        assert_eq!(blobs.failure(), None);
        blobs.put("a/3", Bytes::from("y")).await.unwrap();
    }

    #[tokio::test]
    async fn a_crash_while_names_are_renewed_loses_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let open = || DiskBlobs::open(directory.path().join("blobs")).unwrap();
        open().put("a/b/1", Bytes::from("x")).await.unwrap();
        for part in ["a", "a/b"] {
            let path = directory.path().join("blobs").join(part);
            fs::rename(&path, format!("{}{AGAIN}", path.display())).unwrap();
            make_note(&directory.path().join("blobs")).unwrap();
            assert_eq!(open().get("a/b/1", 0..1).await.unwrap(), "x");
        }
        assert_eq!(open().list("", "", 10).await.unwrap(), ["a/b/1"]);
        let names = fs::read_dir(directory.path().join("blobs")).unwrap();
        assert_eq!(names.count(), 1, "no note is left");
    }

    #[tokio::test]
    async fn failed_writes_leave_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let blobs = DiskBlobs::open(directory.path()).unwrap();
        blobs.put("a", Bytes::from("x")).await.unwrap();
        // `a` is a file, so it cannot be a directory.
        assert!(blobs.put("a/b", Bytes::from("y")).await.is_err());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        assert_eq!(blobs.list("", "", 10).await.unwrap(), ["a"]);
        blobs.delete("a/b").await.unwrap();
    }

    #[tokio::test]
    async fn only_old_unfinished_files_are_removed() {
        let directory = tempfile::tempdir().unwrap();
        DiskBlobs::open(directory.path()).unwrap();
        let path = |name| directory.path().join(format!("{UNFINISHED}{name}"));
        for name in ["old", "new"] {
            fs::write(path(name), "half").unwrap();
        }
        let past = SystemTime::now() - 2 * UNFINISHED_AGE;
        let old = File::options().write(true).open(path("old")).unwrap();
        old.set_modified(past).unwrap();
        let blobs = DiskBlobs::open(directory.path()).unwrap();
        assert!(!path("old").exists() && path("new").exists());
        assert!(blobs.list("", "", 10).await.unwrap().is_empty());
        let put = blobs.put(".tmp-new", Bytes::new()).await;
        assert!(matches!(put, Err(BlobError::InvalidKey)));
    }
}
