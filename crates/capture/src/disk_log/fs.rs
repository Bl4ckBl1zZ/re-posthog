//! The few file-system calls the log makes, so that tests can make them fail.

use std::io::{self, ErrorKind};
use std::os::unix::fs::FileExt;
use std::path::Path;

pub(super) trait Fs: Send + Sync + 'static {
    /// Names in a directory, or `None` if it does not exist.
    fn list(&self, dir: &Path) -> io::Result<Option<Vec<String>>>;
    fn create_dir(&self, path: &Path) -> io::Result<()>;
    /// Opens a directory, only to sync it.
    fn open_dir(&self, path: &Path) -> io::Result<Box<dyn File>>;
    /// Creates a file that must not exist yet.
    fn create(&self, path: &Path) -> io::Result<Box<dyn File>>;
    fn open(&self, path: &Path) -> io::Result<Box<dyn File>>;
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Bytes that this process may still write to the disk of `dir`.
    fn free(&self, dir: &Path) -> io::Result<u64>;
    /// Takes an exclusive lock that ends when the result is dropped.
    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>>;
}

pub(super) trait File: Send + Sync {
    fn len(&self) -> io::Result<u64>;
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
const BLOCK: usize = 4096;

/// Fills `buf`. What the disk cannot read becomes zeros, so that a checksum fails
/// and the reader goes on, instead of failing on the same bad sector forever.
pub(super) fn read_or_zero(file: &dyn File, buf: &mut [u8], pos: u64) -> io::Result<()> {
    match read_full(file, buf, pos) {
        Err(e) if e.raw_os_error() == Some(EIO) => {}
        result => return result,
    }
    let mut done = 0;
    while done < buf.len() {
        let at = pos + done as u64;
        let end = (done + until_next_block(at)).min(buf.len());
        let block = &mut buf[done..end];
        done = end;
        let mut tries = 0;
        loop {
            match read_full(file, block, at) {
                Err(e) if e.raw_os_error() == Some(EIO) && tries < 2 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(e) if e.raw_os_error() == Some(EIO) => {
                    block.fill(0);
                    break;
                }
                Err(e) => return Err(e),
                Ok(()) => break,
            }
        }
    }
    Ok(())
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

    fn open_dir(&self, path: &Path) -> io::Result<Box<dyn File>> {
        Ok(Box::new(std::fs::File::open(path)?))
    }

    fn create(&self, path: &Path) -> io::Result<Box<dyn File>> {
        let mut options = std::fs::File::options();
        options.read(true).write(true).create_new(true);
        Ok(Box::new(options.open(path)?))
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn File>> {
        let file = std::fs::File::options().read(true).write(true).open(path)?;
        Ok(Box::new(file))
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn free(&self, dir: &Path) -> io::Result<u64> {
        let stats = rustix::fs::statvfs(dir)?;
        Ok(stats.f_bavail.saturating_mul(stats.f_frsize))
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

impl File for std::fs::File {
    fn len(&self) -> io::Result<u64> {
        Ok(self.metadata()?.len())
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
