//! The few file-system calls the log makes, so that tests can make them fail.

use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

use rustix::fs::{AtFlags, Mode, OFlags};

pub(super) trait Fs: Send + Sync + 'static {
    /// Names in a directory, or `None` if it does not exist.
    fn list(&self, dir: &Path) -> io::Result<Option<Vec<String>>>;
    fn create_dir(&self, path: &Path) -> io::Result<()>;
    /// Fails if something is in it.
    fn remove_dir(&self, path: &Path) -> io::Result<()>;
    fn open_dir(&self, path: &Path) -> io::Result<Box<dyn Dir>>;
    /// Takes an exclusive lock that ends when the result is dropped.
    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>>;
}

/// An open directory. It stays the same one if its path leads elsewhere later, so a
/// file is not missing only because the directory was moved.
pub(super) trait Dir: Send + Sync {
    fn open(&self, name: &str) -> io::Result<Box<dyn File>>;
    /// Creates a file that must not exist yet.
    fn create(&self, name: &str) -> io::Result<Box<dyn File>>;
    fn rename(&self, from: &str, to: &str) -> io::Result<()>;
    /// Removes a file.
    fn remove(&self, name: &str) -> io::Result<()>;
    fn sync(&self) -> io::Result<()>;
    /// Bytes that this process may still write to its disk.
    fn free(&self) -> io::Result<u64>;
    /// Whether `path` leads to this directory.
    fn is_at(&self, path: &Path) -> io::Result<bool>;
}

pub(super) trait File: Send + Sync {
    fn len(&self) -> io::Result<u64>;
    /// Number of names. 0 after it was deleted.
    fn links(&self) -> io::Result<u64>;
    /// May read less than asked for.
    fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize>;
    /// May write less than asked for.
    fn write_at(&self, buf: &[u8], pos: u64) -> io::Result<usize>;
    fn set_len(&self, len: u64) -> io::Result<()>;
    /// Data and metadata. Segments grow with every write, so leaving out the
    /// metadata would save nothing.
    fn sync(&self) -> io::Result<()>;
}

pub(super) fn write_all(file: &dyn File, mut buf: &[u8], mut pos: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match file.write_at(buf, pos) {
            Ok(0) => return Err(ErrorKind::WriteZero.into()),
            Ok(n) => {
                buf = &buf[n..];
                pos += n as u64;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The disk, a quota or the file system has no room. It may have some later.
pub(super) fn is_out_of_space(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge
    )
}

/// Bytes from `pos` to the end of its block on disk.
pub(super) fn until_next_block(pos: u64) -> usize {
    BLOCK - (pos % BLOCK as u64) as usize
}

const EIO: i32 = 5;
pub(super) const BLOCK: usize = 4096;
/// Pauses for bad blocks in one call of [`read_or_zero`].
const PAUSES: usize = 20;

/// Fills `buf`, with zeros for what the disk cannot read, so that a checksum fails.
/// Returns whether there was such a block. It may be readable again later, so its
/// contents must not be given up because of this alone.
pub(super) fn read_or_zero(file: &dyn File, buf: &mut [u8], pos: u64) -> io::Result<bool> {
    let mut pauses = 0;
    read_blocks(file, buf, pos, |block, at| {
        let mut result = read_full(file, block, at);
        while matches!(&result, Err(e) if e.raw_os_error() == Some(EIO)) && pauses < PAUSES {
            pauses += 1;
            std::thread::sleep(std::time::Duration::from_millis(5));
            result = read_full(file, block, at);
        }
        match result {
            Err(e) if e.raw_os_error() == Some(EIO) => Ok(false),
            result => result.map(|()| true),
        }
    })
}

/// Fills `buf` in one go, or if that fails, block by block. `read` says whether it
/// could read a block; if not, that becomes zeros. Returns whether any failed.
pub(super) fn read_blocks(
    file: &dyn File,
    buf: &mut [u8],
    pos: u64,
    mut read: impl FnMut(&mut [u8], u64) -> io::Result<bool>,
) -> io::Result<bool> {
    if read_full(file, buf, pos).is_ok() {
        return Ok(false);
    }
    let (mut done, mut failed) = (0, false);
    while done < buf.len() {
        let at = pos + done as u64;
        let end = (done + until_next_block(at)).min(buf.len());
        let block = &mut buf[done..end];
        if !read(block, at)? {
            block.fill(0);
            failed = true;
        }
        done = end;
    }
    Ok(failed)
}

/// Bytes after the end of the file become zeros.
pub(super) fn read_full(file: &dyn File, mut buf: &mut [u8], mut pos: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match file.read_at(buf, pos) {
            Ok(0) => {
                buf.fill(0);
                return Ok(());
            }
            Ok(n) => {
                buf = &mut buf[n..];
                pos += n as u64;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The real one.
pub(super) struct Disk;

impl Fs for Disk {
    fn list(&self, dir: &Path) -> io::Result<Option<Vec<String>>> {
        let entries = match std::fs::read_dir(dir) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            entries => entries?,
        };
        let names = entries.map(|e| Ok(e?.file_name().to_string_lossy().into_owned()));
        names.collect::<io::Result<Vec<_>>>().map(Some)
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::create_dir(path)
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_dir(path)
    }

    fn open_dir(&self, path: &Path) -> io::Result<Box<dyn Dir>> {
        Ok(Box::new(OpenDir(std::fs::File::open(path)?)))
    }

    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>> {
        let mut options = std::fs::File::options();
        let file = options
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        file.try_lock()?;
        Ok(Box::new(file))
    }
}

struct OpenDir(std::fs::File);

impl OpenDir {
    fn file(&self, name: &str, flags: OFlags) -> io::Result<Box<dyn File>> {
        let flags = flags | OFlags::RDWR | OFlags::CLOEXEC;
        let file = rustix::fs::openat(&self.0, name, flags, Mode::from_raw_mode(0o666))?;
        Ok(Box::new(std::fs::File::from(file)))
    }
}

impl Dir for OpenDir {
    fn open(&self, name: &str) -> io::Result<Box<dyn File>> {
        self.file(name, OFlags::empty())
    }

    fn create(&self, name: &str) -> io::Result<Box<dyn File>> {
        self.file(name, OFlags::CREATE | OFlags::EXCL)
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        Ok(rustix::fs::renameat(&self.0, from, &self.0, to)?)
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::empty())?)
    }

    fn sync(&self) -> io::Result<()> {
        self.0.sync_all()
    }

    fn free(&self) -> io::Result<u64> {
        let stats = rustix::fs::fstatvfs(&self.0)?;
        Ok(stats.f_bavail.saturating_mul(stats.f_frsize))
    }

    fn is_at(&self, path: &Path) -> io::Result<bool> {
        let there = match std::fs::metadata(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
            there => there?,
        };
        let here = self.0.metadata()?;
        Ok((there.dev(), there.ino()) == (here.dev(), here.ino()))
    }
}

impl File for std::fs::File {
    fn len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
    }

    fn links(&self) -> io::Result<u64> {
        Ok(self.metadata()?.nlink())
    }

    fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
        FileExt::read_at(self, buf, pos)
    }

    fn write_at(&self, buf: &[u8], pos: u64) -> io::Result<usize> {
        FileExt::write_at(self, buf, pos)
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        std::fs::File::set_len(self, len)
    }

    fn sync(&self) -> io::Result<()> {
        self.sync_all()
    }
}
