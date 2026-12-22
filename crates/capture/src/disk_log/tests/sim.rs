//! A disk in memory that can lose power, fail calls and get full.
//!
//! It promises as little as a real one may: written data is durable only after a
//! sync of the file, a new, renamed or removed name only after a sync of its
//! directory, and after a failed sync the data is dropped although it can still be
//! read.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use super::super::fs::{File, Fs};

const SECTOR: usize = 512;

/// Small random numbers that can be repeated.
#[derive(Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % n.max(1)
    }

    pub fn coin(&mut self) -> bool {
        self.below(2) == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    CreateDir,
    Create,
    Rename,
    Remove,
    Write,
    SetLen,
    Sync,
    SyncDir,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// This call and all later ones fail. A write may be done in part.
    PowerOff,
    /// Fails without an effect. A sync loses what it should have stored.
    Eio,
    /// A write stores a part, then the disk is full once.
    ShortThenFull,
}

#[derive(Default)]
struct Node {
    /// What reads return.
    now: Vec<u8>,
    /// What survives a power loss.
    disk: Vec<u8>,
    /// Sectors that the next sync will store.
    dirty: BTreeSet<usize>,
    len_dirty: bool,
}

impl Node {
    fn write(&mut self, buf: &[u8], pos: usize) {
        if self.now.len() < pos + buf.len() {
            self.now.resize(pos + buf.len(), 0);
        }
        self.now[pos..pos + buf.len()].copy_from_slice(buf);
        let sectors = pos / SECTOR..(pos + buf.len()).div_ceil(SECTOR);
        self.dirty.extend(sectors);
        self.len_dirty = true;
    }

    fn store(&mut self, sector: usize) {
        let start = sector * SECTOR;
        let end = (start + SECTOR).min(self.now.len());
        if start >= end {
            return;
        }
        if self.disk.len() < end {
            self.disk.resize(end, 0);
        }
        self.disk[start..end].copy_from_slice(&self.now[start..end]);
    }

    fn sync(&mut self) {
        for sector in std::mem::take(&mut self.dirty) {
            self.store(sector);
        }
        if std::mem::take(&mut self.len_dirty) {
            self.disk.resize(self.now.len(), 0);
        }
    }

    fn lose(&mut self, rng: Option<&mut Rng>) {
        if let Some(rng) = rng {
            for sector in std::mem::take(&mut self.dirty) {
                if rng.coin() {
                    self.store(sector);
                }
            }
            if self.len_dirty && rng.coin() {
                self.disk.resize(self.now.len(), 0);
            }
        }
        self.dirty.clear();
        self.len_dirty = false;
        self.now = self.disk.clone();
    }
}

#[derive(Clone)]
enum Change {
    Add(String, usize),
    Remove(String),
    Rename(String, String, usize),
}

fn apply(names: &mut BTreeMap<String, usize>, change: Change) {
    match change {
        Change::Add(name, node) => {
            names.insert(name, node);
        }
        Change::Remove(name) => {
            names.remove(&name);
        }
        Change::Rename(from, to, node) => {
            names.remove(&from);
            names.insert(to, node);
        }
    }
}

#[derive(Default)]
struct Dir {
    now: BTreeMap<String, usize>,
    disk: BTreeMap<String, usize>,
    pending: Vec<Change>,
}

#[derive(Default)]
struct Sim {
    files: BTreeMap<usize, Node>,
    dirs: BTreeMap<usize, Dir>,
    nodes: usize,
    calls: u64,
    faults: Vec<(u64, Option<Op>, Fault)>,
    off: bool,
    full_once: bool,
    history: Vec<(Op, String)>,
    capacity: Option<u64>,
    locks: HashSet<PathBuf>,
    bad: BTreeSet<(PathBuf, u64)>,
    /// Syncs of files whose path contains this wait.
    hold: Option<String>,
    waiting: usize,
    lie_about_files: bool,
    lie_about_dirs: bool,
    rng: Option<Rng>,
}

pub const ROOT: &str = "/log";

#[derive(Clone)]
pub struct SimFs(Arc<(Mutex<Sim>, Condvar)>);

impl SimFs {
    pub fn new() -> Self {
        let mut sim = Sim {
            nodes: 1,
            ..Sim::default()
        };
        sim.dirs.insert(0, Dir::default());
        Self(Arc::new((Mutex::new(sim), Condvar::new())))
    }

    fn with<T>(&self, f: impl FnOnce(&mut Sim) -> T) -> T {
        f(&mut self.0.0.lock().unwrap())
    }

    /// An independent disk with the same files, all of them durable.
    pub fn copy(&self) -> Self {
        let copy = Self::new();
        self.with(|from| {
            copy.with(|to| {
                to.nodes = from.nodes;
                for (&id, node) in &from.files {
                    let (now, disk) = (node.now.clone(), node.now.clone());
                    let node = Node {
                        now,
                        disk,
                        ..Node::default()
                    };
                    to.files.insert(id, node);
                }
                for (&id, dir) in &from.dirs {
                    let (now, disk) = (dir.now.clone(), dir.now.clone());
                    let pending = Vec::new();
                    to.dirs.insert(id, Dir { now, disk, pending });
                }
            });
        });
        copy
    }

    /// Power is lost and comes back. With random numbers, any part of what was
    /// not synced survives; without, nothing of it.
    pub fn crash(&self, mut rng: Option<Rng>) {
        self.with(|sim| {
            for node in sim.files.values_mut() {
                node.lose(rng.as_mut());
            }
            for dir in sim.dirs.values_mut() {
                for change in std::mem::take(&mut dir.pending) {
                    if rng.as_mut().is_some_and(Rng::coin) {
                        apply(&mut dir.disk, change);
                    }
                }
                dir.now = dir.disk.clone();
            }
            sim.off = false;
            sim.full_once = false;
            sim.faults.clear();
        });
    }

    /// Number of calls that changed something, or tried to.
    pub fn calls(&self) -> u64 {
        self.with(|sim| sim.calls)
    }

    /// The call after `skip` more ones fails, counting only `op` if it is given.
    pub fn fail(&self, skip: u64, op: Option<Op>, fault: Fault) {
        self.with(|sim| sim.faults.push((skip, op, fault)));
    }

    pub fn clear_faults(&self) {
        self.with(|sim| sim.faults.clear());
    }

    pub fn is_off(&self) -> bool {
        self.with(|sim| sim.off)
    }

    pub fn set_rng(&self, rng: Rng) {
        self.with(|sim| sim.rng = Some(rng));
    }

    pub fn set_capacity(&self, bytes: Option<u64>) {
        self.with(|sim| sim.capacity = bytes);
    }

    pub fn used(&self) -> u64 {
        self.with(|sim| sim.used())
    }

    /// Syncs claim to work but do nothing, like a log that forgets them.
    pub fn lie(&self, files: bool, dirs: bool) {
        self.with(|sim| (sim.lie_about_files, sim.lie_about_dirs) = (files, dirs));
    }

    pub fn hold_syncs(&self, path: Option<&str>) {
        self.with(|sim| sim.hold = path.map(str::to_owned));
        self.0.1.notify_all();
    }

    /// Waits until a sync hangs because of `hold_syncs`.
    pub fn wait_for_held_sync(&self) {
        let mut sim = self.0.0.lock().unwrap();
        while sim.waiting == 0 {
            sim = self.0.1.wait(sim).unwrap();
        }
    }

    pub fn take_history(&self) -> Vec<(Op, String)> {
        self.with(|sim| std::mem::take(&mut sim.history))
    }

    pub fn names(&self, dir: &str) -> Vec<String> {
        self.list(&Path::new(ROOT).join(dir)).unwrap().unwrap()
    }

    pub fn contents(&self, path: &str) -> Vec<u8> {
        let path = Path::new(ROOT).join(path);
        self.with(|sim| {
            let id = sim.file(&path).unwrap();
            sim.files[&id].now.clone()
        })
    }

    /// Changes a file behind the back of the log, durably.
    pub fn edit(&self, path: &str, change: impl FnOnce(&mut Vec<u8>)) {
        let path = Path::new(ROOT).join(path);
        self.with(|sim| {
            let id = sim.file(&path).unwrap();
            let node = sim.files.get_mut(&id).unwrap();
            change(&mut node.now);
            node.disk = node.now.clone();
        });
    }

    /// Removes a file or directory behind the back of the log, durably.
    pub fn erase(&self, path: &str) {
        let path = Path::new(ROOT).join(path);
        self.with(|sim| {
            let (dir, name) = sim.parent(&path).unwrap();
            let dir = sim.dirs.get_mut(&dir).unwrap();
            dir.now.remove(&name).unwrap();
            dir.disk.remove(&name);
        });
    }

    /// Reads of the block at `pos` fail.
    pub fn break_block(&self, path: &str, pos: u64) {
        let path = Path::new(ROOT).join(path);
        self.with(|sim| sim.bad.insert((path, pos / 4096)));
    }
}

fn eio() -> io::Error {
    io::Error::from_raw_os_error(5)
}

fn no_power() -> io::Error {
    io::Error::other("the power is off")
}

fn missing() -> io::Error {
    ErrorKind::NotFound.into()
}

impl Sim {
    fn used(&self) -> u64 {
        let names = self.dirs.values().flat_map(|dir| dir.now.values());
        let files = names.filter_map(|id| self.files.get(id));
        let blocks = files.map(|file| file.now.len().div_ceil(4096));
        blocks.sum::<usize>() as u64 * 4096
    }

    fn lookup(&self, path: &Path) -> io::Result<usize> {
        let mut id = 0;
        for part in path.strip_prefix(ROOT).unwrap().components() {
            let name = part.as_os_str().to_str().unwrap();
            let dir = self.dirs.get(&id).ok_or_else(missing)?;
            id = *dir.now.get(name).ok_or_else(missing)?;
        }
        Ok(id)
    }

    fn file(&self, path: &Path) -> io::Result<usize> {
        let id = self.lookup(path)?;
        self.files.contains_key(&id).then_some(id).ok_or_else(missing)
    }

    fn parent(&self, path: &Path) -> io::Result<(usize, String)> {
        let name = path.file_name().unwrap().to_str().unwrap();
        Ok((self.lookup(path.parent().unwrap())?, name.to_owned()))
    }

    /// Counts a call and returns what should go wrong with it.
    fn call(&mut self, op: Op, path: &Path) -> io::Result<Option<Fault>> {
        if self.off {
            return Err(no_power());
        }
        self.calls += 1;
        let name = path.strip_prefix(ROOT).unwrap().to_str().unwrap();
        self.history.push((op, name.to_owned()));
        let mut hit = None;
        self.faults.retain_mut(|(skip, only, fault)| {
            if only.is_some_and(|only| only != op) {
                return true;
            }
            if *skip > 0 || hit.is_some() {
                *skip = skip.saturating_sub(1);
                return true;
            }
            hit = Some(*fault);
            false
        });
        if hit == Some(Fault::PowerOff) {
            self.off = true;
        }
        Ok(hit)
    }

    /// For calls that happen completely or not at all.
    fn simple(&mut self, op: Op, path: &Path) -> io::Result<()> {
        match self.call(op, path)? {
            None => Ok(()),
            Some(Fault::ShortThenFull) => Err(ErrorKind::StorageFull.into()),
            Some(_) => Err(eio()),
        }
    }

    fn change(&mut self, dir: usize, change: Change) {
        let dir = self.dirs.get_mut(&dir).unwrap();
        apply(&mut dir.now, change.clone());
        dir.pending.push(change);
    }
}

impl Fs for SimFs {
    fn list(&self, dir: &Path) -> io::Result<Option<Vec<String>>> {
        self.with(|sim| {
            if sim.off {
                return Err(no_power());
            }
            let Ok(id) = sim.lookup(dir) else {
                return Ok(None);
            };
            Ok(Some(sim.dirs[&id].now.keys().cloned().collect()))
        })
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.with(|sim| {
            sim.simple(Op::CreateDir, path)?;
            let (dir, name) = sim.parent(path)?;
            let id = sim.nodes;
            sim.nodes += 1;
            sim.dirs.insert(id, Dir::default());
            sim.change(dir, Change::Add(name, id));
            Ok(())
        })
    }

    fn open_dir(&self, path: &Path) -> io::Result<Box<dyn File>> {
        self.with(|sim| {
            let id = sim.lookup(path)?;
            assert!(sim.dirs.contains_key(&id));
            Ok(self.handle(id, path))
        })
    }

    fn create(&self, path: &Path) -> io::Result<Box<dyn File>> {
        self.with(|sim| {
            sim.simple(Op::Create, path)?;
            if sim.lookup(path).is_ok() {
                return Err(ErrorKind::AlreadyExists.into());
            }
            let (dir, name) = sim.parent(path)?;
            let id = sim.nodes;
            sim.nodes += 1;
            sim.files.insert(id, Node::default());
            sim.change(dir, Change::Add(name, id));
            Ok(self.handle(id, path))
        })
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn File>> {
        self.with(|sim| {
            if sim.off {
                return Err(no_power());
            }
            Ok(self.handle(sim.file(path)?, path))
        })
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.with(|sim| {
            sim.simple(Op::Rename, to)?;
            let id = sim.lookup(from)?;
            let ((dir, from), (other, to)) = (sim.parent(from)?, sim.parent(to)?);
            assert_eq!(dir, other);
            sim.change(dir, Change::Rename(from, to, id));
            Ok(())
        })
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        self.with(|sim| {
            sim.file(path)?;
            sim.simple(Op::Remove, path)?;
            let (dir, name) = sim.parent(path)?;
            sim.change(dir, Change::Remove(name));
            Ok(())
        })
    }

    fn free(&self, _dir: &Path) -> io::Result<u64> {
        self.with(|sim| {
            Ok(sim.capacity.unwrap_or(1 << 40).saturating_sub(sim.used()))
        })
    }

    fn lock(&self, path: &Path) -> io::Result<Box<dyn Send + Sync>> {
        self.with(|sim| {
            if sim.off {
                return Err(no_power());
            }
            if !sim.locks.insert(path.to_owned()) {
                return Err(ErrorKind::WouldBlock.into());
            }
            Ok(Box::new(Lock(self.clone(), path.to_owned())) as Box<_>)
        })
    }
}

struct Lock(SimFs, PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        self.0.with(|sim| sim.locks.remove(&self.1));
    }
}

struct Handle {
    fs: SimFs,
    id: usize,
    path: PathBuf,
}

impl SimFs {
    fn handle(&self, id: usize, path: &Path) -> Box<dyn File> {
        Box::new(Handle {
            fs: self.clone(),
            id,
            path: path.to_owned(),
        })
    }
}

impl File for Handle {
    fn len(&self) -> io::Result<u64> {
        self.fs.with(|sim| Ok(sim.files[&self.id].now.len() as u64))
    }

    fn read_at(&self, buf: &mut [u8], pos: u64) -> io::Result<usize> {
        self.fs.with(|sim| {
            if sim.off {
                return Err(no_power());
            }
            let blocks = pos / 4096..=(pos + buf.len() as u64).saturating_sub(1) / 4096;
            let mut bad = sim.bad.iter();
            if bad.any(|(path, n)| *path == self.path && blocks.contains(n)) {
                return Err(eio());
            }
            let data = &sim.files[&self.id].now;
            let start = usize::try_from(pos).unwrap().min(data.len());
            // Never everything at once, so that callers have to go on.
            let n = buf.len().min(data.len() - start).min(10_000);
            buf[..n].copy_from_slice(&data[start..start + n]);
            Ok(n)
        })
    }

    fn write_at(&self, buf: &[u8], pos: u64) -> io::Result<usize> {
        self.fs.with(|sim| {
            let fault = sim.call(Op::Write, &self.path)?;
            if std::mem::take(&mut sim.full_once) {
                return Err(ErrorKind::StorageFull.into());
            }
            let pos = usize::try_from(pos).unwrap();
            let part = match &mut sim.rng {
                Some(rng) => usize::try_from(rng.below(buf.len() as u64)).unwrap(),
                None => buf.len() / 2,
            };
            let len = sim.files[&self.id].now.len();
            let grows = ((pos + buf.len()).div_ceil(4096)).saturating_sub(len.div_ceil(4096));
            let free = sim.capacity.map(|all| all.saturating_sub(sim.used()));
            let node = sim.files.get_mut(&self.id).unwrap();
            match fault {
                Some(Fault::PowerOff) => {
                    node.write(&buf[..part], pos);
                    return Err(eio());
                }
                Some(Fault::Eio) => return Err(eio()),
                Some(Fault::ShortThenFull) => {
                    let part = part.max(1);
                    node.write(&buf[..part], pos);
                    sim.full_once = true;
                    return Ok(part);
                }
                None => {}
            }
            if let Some(free) = free.filter(|&free| (grows * 4096) as u64 > free) {
                let end = len.next_multiple_of(4096) + usize::try_from(free).unwrap();
                let fits = end.saturating_sub(pos).min(buf.len());
                if fits == 0 {
                    return Err(ErrorKind::StorageFull.into());
                }
                node.write(&buf[..fits], pos);
                return Ok(fits);
            }
            node.write(buf, pos);
            Ok(buf.len())
        })
    }

    fn set_len(&self, len: u64) -> io::Result<()> {
        self.fs.with(|sim| {
            sim.simple(Op::SetLen, &self.path)?;
            let node = sim.files.get_mut(&self.id).unwrap();
            node.now.resize(usize::try_from(len).unwrap(), 0);
            node.len_dirty = true;
            Ok(())
        })
    }

    fn sync(&self) -> io::Result<()> {
        let (mutex, changed) = &*self.fs.0;
        let mut sim = mutex.lock().unwrap();
        let path = self.path.to_str().unwrap();
        while sim.hold.as_ref().is_some_and(|held| path.contains(held)) {
            sim.waiting += 1;
            changed.notify_all();
            sim = changed.wait(sim).unwrap();
            sim.waiting -= 1;
        }
        let is_dir = sim.dirs.contains_key(&self.id);
        let op = if is_dir { Op::SyncDir } else { Op::Sync };
        let fault = sim.call(op, &self.path)?;
        let mut rng = sim.rng.clone();
        if let Some(fault) = fault {
            if fault != Fault::PowerOff {
                // The kernel forgets what it could not store.
                if let Some(dir) = sim.dirs.get_mut(&self.id) {
                    dir.pending.clear();
                } else {
                    let node = sim.files.get_mut(&self.id).unwrap();
                    for sector in std::mem::take(&mut node.dirty) {
                        if rng.as_mut().is_some_and(Rng::coin) {
                            node.store(sector);
                        }
                    }
                    node.len_dirty = false;
                }
            }
            return Err(eio());
        }
        let lies = if is_dir {
            sim.lie_about_dirs
        } else {
            sim.lie_about_files
        };
        if lies {
            return Ok(());
        }
        if let Some(dir) = sim.dirs.get_mut(&self.id) {
            dir.pending.clear();
            dir.disk = dir.now.clone();
        } else {
            sim.files.get_mut(&self.id).unwrap().sync();
        }
        Ok(())
    }
}
