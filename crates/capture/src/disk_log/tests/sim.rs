//! A disk in memory that can lose power, fail calls and get full.
//!
//! It promises as little as a real one may: written data is durable only after a
//! sync of the file, a new, renamed or removed name only after a sync of its
//! directory, and after a failed sync the data is dropped although it can still be
//! read.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use super::super::fs::{Dir as OpenDir, File, Fs};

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
    /// This call and all later ones fail, but the machine goes on: `restart` keeps
    /// everything that was written.
    Kill,
    /// Fails without an effect. A sync loses what it should have stored.
    Eio,
    /// A write stores a part, then the disk is full once.
    ShortThenFull,
    /// A write stores a part and fails.
    Partial,
}

/// Calls that can be made to wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Open,
    Sync,
    Remove,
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
    faults: Vec<(u64, Option<Op>, Fault)>,
    off: bool,
    full_once: bool,
    capacity: Option<u64>,
    locks: HashSet<PathBuf>,
    bad: BTreeSet<(PathBuf, u64)>,
    /// Calls of this kind wait if their path contains the text.
    hold: Option<(Held, String)>,
    waiting: usize,
    lie_about_files: bool,
    lie_about_dirs: bool,
    rng: Option<Rng>,
    /// Some calls take longer.
    delays: Option<Rng>,
}

pub const ROOT: &str = "/log";
const TOP: &str = "/";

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

    /// Some calls take a little longer, so that the threads of the log and the test
    /// overtake each other more often than on a quiet machine.
    pub fn set_delays(&self, rng: Rng) {
        self.with(|sim| sim.delays = Some(rng));
    }

    /// Before a call that changes the disk, outside of the lock.
    fn delay(&self) {
        let wait = self.with(|sim| sim.delays.as_mut().map_or(0, |rng| rng.below(400)));
        if (1..20).contains(&wait) {
            std::thread::sleep(std::time::Duration::from_micros(wait * 10));
        }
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

    /// After a kill: the kernel still has everything.
    pub fn restart(&self) {
        self.with(|sim| {
            sim.off = false;
            sim.full_once = false;
            sim.faults.clear();
        });
    }

    /// The call after `skip` more ones fails, counting only `op` if it is given.
    pub fn fail(&self, skip: u64, op: Option<Op>, fault: Fault) {
        self.with(|sim| sim.faults.push((skip, op, fault)));
    }

    pub fn clear_faults(&self) {
        self.delay();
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

    /// Waits while this call is held.
    fn enter(&self, call: Held, path: &Path) -> MutexGuard<'_, Sim> {
        self.delay();
        let (mutex, changed) = &*self.0;
        let mut sim = mutex.lock().unwrap();
        let path = path.to_str().unwrap();
        while sim
            .hold
            .as_ref()
            .is_some_and(|(held, part)| *held == call && path.contains(part))
        {
            sim.waiting += 1;
            changed.notify_all();
            sim = changed.wait(sim).unwrap();
            sim.waiting -= 1;
        }
        sim
    }

    pub fn hold(&self, call: Held, path: &str) {
        self.with(|sim| sim.hold = Some((call, path.to_owned())));
        self.0.1.notify_all();
    }

    pub fn release(&self) {
        self.with(|sim| sim.hold = None);
        self.0.1.notify_all();
    }

    /// Waits until a call hangs because of `hold`.
    pub fn wait_for_held(&self) {
        let mut sim = self.0.0.lock().unwrap();
        while sim.waiting == 0 {
            sim = self.0.1.wait(sim).unwrap();
        }
    }

    pub fn names(&self, dir: &str) -> Vec<String> {
        self.try_names(dir).unwrap()
    }

    /// Of a directory with an absolute path.
    pub fn names_at(&self, dir: &str) -> Vec<String> {
        self.list(Path::new(dir)).unwrap().unwrap_or_default()
    }

    /// `None` without power.
    pub fn try_names(&self, dir: &str) -> Option<Vec<String>> {
        self.delay();
        self.list(&Path::new(ROOT).join(dir)).ok().flatten()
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

    /// Gives a file another name, durably.
    pub fn link(&self, from: &str, to: &str) {
        let (from, to) = (Path::new(ROOT).join(from), Path::new(ROOT).join(to));
        self.with(|sim| {
            let id = sim.file(&from).unwrap();
            let (dir, name) = sim.parent(&to).unwrap();
            let dir = sim.dirs.get_mut(&dir).unwrap();
            dir.now.insert(name.clone(), id);
            dir.disk.insert(name, id);
        });
    }

    /// Moves something behind the back of the log, durably. Paths are absolute.
    pub fn relocate(&self, from: &str, to: &str) {
        self.with(|sim| {
            let id = sim.lookup(Path::new(from)).unwrap();
            for (path, add) in [(from, false), (to, true)] {
                let (dir, name) = sim.parent(Path::new(path)).unwrap();
                let dir = sim.dirs.get_mut(&dir).unwrap();
                for names in [&mut dir.now, &mut dir.disk] {
                    if add {
                        names.insert(name.clone(), id);
                    } else {
                        names.remove(&name);
                    }
                }
            }
        });
    }

    /// Broken blocks can be read again.
    pub fn heal(&self) {
        self.with(|sim| sim.bad.clear());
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
        for part in path.strip_prefix(TOP).unwrap().components() {
            let name = part.as_os_str().to_str().unwrap();
            let dir = self.dirs.get(&id).ok_or_else(missing)?;
            id = *dir.now.get(name).ok_or_else(missing)?;
        }
        Ok(id)
    }

    fn file(&self, path: &Path) -> io::Result<usize> {
        let id = self.lookup(path)?;
        self.files
            .contains_key(&id)
            .then_some(id)
            .ok_or_else(missing)
    }

    fn parent(&self, path: &Path) -> io::Result<(usize, String)> {
        let name = path.file_name().unwrap().to_str().unwrap();
        Ok((self.lookup(path.parent().unwrap())?, name.to_owned()))
    }

    /// Counts a call and returns what should go wrong with it.
    fn call(&mut self, op: Op) -> io::Result<Option<Fault>> {
        if self.off {
            return Err(no_power());
        }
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
        if matches!(hit, Some(Fault::PowerOff | Fault::Kill)) {
            self.off = true;
        }
        Ok(hit)
    }

    /// For calls that happen completely or not at all.
    fn simple(&mut self, op: Op) -> io::Result<()> {
        match self.call(op)? {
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
            sim.simple(Op::CreateDir)?;
            let (dir, name) = sim.parent(path)?;
            let id = sim.nodes;
            sim.nodes += 1;
            sim.dirs.insert(id, Dir::default());
            sim.change(dir, Change::Add(name, id));
            Ok(())
        })
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.with(|sim| {
            sim.simple(Op::Remove)?;
            let id = sim.lookup(path)?;
            if !sim.dirs[&id].now.is_empty() {
                return Err(ErrorKind::DirectoryNotEmpty.into());
            }
            let (dir, name) = sim.parent(path)?;
            sim.change(dir, Change::Remove(name));
            Ok(())
        })
    }

    fn open_dir(&self, path: &Path) -> io::Result<Box<dyn OpenDir>> {
        self.with(|sim| {
            let id = sim.lookup(path)?;
            assert!(sim.dirs.contains_key(&id));
            Ok(Box::new(self.handle(id, path)) as Box<_>)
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
    fn handle(&self, id: usize, path: &Path) -> Handle {
        Handle {
            fs: self.clone(),
            id,
            path: path.to_owned(),
        }
    }
}

impl Handle {
    /// Node of a file in this directory.
    fn entry(&self, sim: &Sim, name: &str) -> io::Result<usize> {
        let id = sim.dirs[&self.id].now.get(name).copied();
        id.ok_or_else(missing)
    }

    fn file(&self, id: usize, name: &str) -> Box<dyn File> {
        Box::new(self.fs.handle(id, &self.path.join(name)))
    }
}

impl OpenDir for Handle {
    fn open(&self, name: &str) -> io::Result<Box<dyn File>> {
        let sim = self.fs.enter(Held::Open, &self.path.join(name));
        if sim.off {
            return Err(no_power());
        }
        let id = self.entry(&sim, name)?;
        Ok(self.file(id, name))
    }

    fn create(&self, name: &str) -> io::Result<Box<dyn File>> {
        self.fs.with(|sim| {
            sim.simple(Op::Create)?;
            if self.entry(sim, name).is_ok() {
                return Err(ErrorKind::AlreadyExists.into());
            }
            let id = sim.nodes;
            sim.nodes += 1;
            sim.files.insert(id, Node::default());
            sim.change(self.id, Change::Add(name.to_owned(), id));
            Ok(self.file(id, name))
        })
    }

    fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        self.fs.with(|sim| {
            sim.simple(Op::Rename)?;
            let id = self.entry(sim, from)?;
            let change = Change::Rename(from.to_owned(), to.to_owned(), id);
            sim.change(self.id, change);
            Ok(())
        })
    }

    fn remove(&self, name: &str) -> io::Result<()> {
        let mut sim = self.fs.enter(Held::Remove, &self.path.join(name));
        self.entry(&sim, name)?;
        sim.simple(Op::Remove)?;
        sim.change(self.id, Change::Remove(name.to_owned()));
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        File::sync(self)
    }

    fn free(&self) -> io::Result<u64> {
        self.fs
            .with(|sim| Ok(sim.capacity.unwrap_or(1 << 40).saturating_sub(sim.used())))
    }

    fn is_at(&self, path: &Path) -> io::Result<bool> {
        self.fs.with(|sim| {
            if sim.off {
                return Err(no_power());
            }
            Ok(sim.lookup(path).is_ok_and(|id| id == self.id))
        })
    }
}

impl File for Handle {
    fn len(&self) -> io::Result<u64> {
        self.fs.with(|sim| Ok(sim.files[&self.id].now.len() as u64))
    }

    fn links(&self) -> io::Result<u64> {
        self.fs.with(|sim| {
            let names = sim.dirs.values().flat_map(|dir| dir.now.values());
            Ok(names.filter(|&&id| id == self.id).count() as u64)
        })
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
        self.fs.delay();
        self.fs.with(|sim| {
            let fault = sim.call(Op::Write)?;
            if std::mem::take(&mut sim.full_once) {
                return Err(ErrorKind::StorageFull.into());
            }
            let pos = usize::try_from(pos).unwrap();
            // The kernel and the disk handle a sector as a whole.
            let one_sector = pos / SECTOR == (pos + buf.len() - 1) / SECTOR;
            let part = match &mut sim.rng {
                _ if one_sector => 0,
                Some(rng) => usize::try_from(rng.below(buf.len() as u64)).unwrap(),
                None => buf.len() / 2,
            };
            let len = sim.files[&self.id].now.len();
            let grows = ((pos + buf.len()).div_ceil(4096)).saturating_sub(len.div_ceil(4096));
            let free = sim.capacity.map(|all| all.saturating_sub(sim.used()));
            let node = sim.files.get_mut(&self.id).unwrap();
            match fault {
                Some(Fault::PowerOff | Fault::Kill | Fault::Partial) => {
                    node.write(&buf[..part], pos);
                    return Err(eio());
                }
                Some(Fault::Eio) => return Err(eio()),
                Some(Fault::ShortThenFull) => {
                    if one_sector {
                        return Err(ErrorKind::StorageFull.into());
                    }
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
            sim.simple(Op::SetLen)?;
            let node = sim.files.get_mut(&self.id).unwrap();
            node.now.resize(usize::try_from(len).unwrap(), 0);
            node.len_dirty = true;
            Ok(())
        })
    }

    fn sync(&self) -> io::Result<()> {
        let mut sim = self.fs.enter(Held::Sync, &self.path);
        let is_dir = sim.dirs.contains_key(&self.id);
        let op = if is_dir { Op::SyncDir } else { Op::Sync };
        let fault = sim.call(op)?;
        let mut rng = sim.rng.clone();
        if let Some(fault) = fault {
            if !matches!(fault, Fault::PowerOff | Fault::Kill) {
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
            for change in std::mem::take(&mut dir.pending) {
                apply(&mut dir.disk, change);
            }
        } else {
            sim.files.get_mut(&self.id).unwrap().sync();
        }
        Ok(())
    }
}
