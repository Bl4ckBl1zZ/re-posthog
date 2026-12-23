//! Reads source maps and symbols of programs in a process of its own. The parser of scripts
//! goes deeper with every nesting of the code, and anybody can name a script to read: one that
//! is made for it ends the process, and that must not be the server.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read as _, Write as _};
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use rustix::process::{Resource, Rlimit, setrlimit};
use serde::Deserialize;
use symbolic::common::Name;
use symbolic::debuginfo::Archive;
use symbolic::sourcemapcache::SourceMapCacheWriter;
use symbolic::symcache::SymCacheConverter;
use symbolic::symcache::transform::{Function, Transformer};
use symbolic_demangle::{Demangle as _, DemangleOptions};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::process::Command;
use zip::ZipArchive;

use crate::symbols::{FULL_NAME, Quick, ignored, rust_name, script_and_map, unpack};

/// What the program is started with to be the reader.
pub const COMMAND: &str = "read-source-map";

const TIME: Duration = Duration::from_secs(20);
/// For programs. Only who has a key can upload them.
const LONG_TIME: Duration = Duration::from_secs(60);
/// Of a program with its symbols, and of its sources.
const MAX_PROGRAM: usize = 1 << 30;
const MAX_SOURCES: usize = 40 << 20;
/// Or less, if the container has less: this process should end before all of its memory is
/// used, as the server is in there too.
const MEMORY: u64 = 2 << 30;
/// Of the answer, which the server holds in its memory.
pub const MAX_ANSWER: u64 = 160 << 20;
/// Comes before the answer.
const START: &[u8] = b"\0source map\0";

/// The whole life of the reader: a file on standard input, and its quick form on standard
/// output. The first byte says which it is.
pub fn read_source_map() -> ExitCode {
    match answer() {
        Some(()) => ExitCode::SUCCESS,
        None => ExitCode::FAILURE,
    }
}

fn answer() -> Option<()> {
    let limit = |resource, most| {
        let (current, maximum) = (Some(most), Some(most));
        setrlimit(resource, Rlimit { current, maximum }).ok()
    };
    limit(Resource::Data, memory())?;
    limit(Resource::Cpu, LONG_TIME.as_secs())?;
    limit(Resource::Core, 0)?;
    // Without memory this process is the one to end.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    let mut kind = [0];
    std::io::stdin().read_exact(&mut kind).ok()?;
    let mut file = vec![];
    std::io::stdin().read_to_end(&mut file).ok()?;
    let mut data = START.to_vec();
    match kind[0] {
        Quick::SCRIPT => {
            let (script, map) = script_and_map(&file).ok()?;
            drop(file);
            let ignored = serde_json::to_vec(&ignored(&map)).ok()?;
            Quick::start(&mut data, Quick::SCRIPT, &ignored).ok()?;
            let writer = SourceMapCacheWriter::new(&script, &map).ok()?;
            writer.serialize(&mut data).ok()?;
        }
        Quick::PROGUARD => {
            let mapping = proguard::ProguardMapping::new(&file);
            mapping.is_valid().then_some(())?;
            Quick::start(&mut data, Quick::PROGUARD, b"null").ok()?;
            proguard::ProguardCache::write(&mapping, &mut data).ok()?;
        }
        _ => program(file, &mut data)?,
    }
    let mut out = std::io::stdout().lock();
    out.write_all(&data).ok()?;
    out.flush().ok()
}

/// Sources of a program, as `posthog-cli` adds them.
#[derive(Deserialize)]
struct Manifest {
    /// The path at the time of building, and the one in the archive.
    files: BTreeMap<String, String>,
}

/// Makes the names of functions readable. Not in the server, as reading a name of C++ takes
/// twice as long for every three bytes that somebody adds with bad intentions.
#[derive(Default)]
struct Readable(HashMap<String, String>);

/// Names that are remembered, as many functions are in others again and again.
const MAX_KNOWN: usize = 50_000;

impl Readable {
    /// None if it is readable, or cannot be made so.
    fn read(&mut self, name: &str) -> Option<String> {
        if let Some(known) = self.0.get(name) {
            return Some(known.clone());
        }
        let readable = rust_name(name).or_else(|| {
            // Has a limit for the length of the result.
            let name = Name::from(name);
            let short = name.demangle(DemangleOptions::name_only())?;
            let full = name.demangle(DemangleOptions::complete())?;
            Some(format!("{short}{FULL_NAME}{full}"))
        })?;
        if self.0.len() < MAX_KNOWN {
            self.0.insert(name.to_owned(), readable.clone());
        }
        Some(readable)
    }
}

impl Transformer for Readable {
    fn transform_function<'f>(&'f mut self, mut function: Function<'f>) -> Function<'f> {
        if let Some(name) = self.read(&function.name) {
            function.name = name.into();
        }
        function
    }
}

/// An archive with a program, or the part of it that has the symbols.
fn program(file: Vec<u8>, data: &mut Vec<u8>) -> Option<()> {
    // Older versions of `posthog-cli` uploaded the archive as it is.
    let archive = match file.starts_with(b"PK") {
        true => file,
        false => unpack(&file, MAX_PROGRAM).ok()?.1,
    };
    let mut archive = ZipArchive::new(Cursor::new(archive)).ok()?;
    let mut sources = BTreeMap::new();
    let mut left = MAX_SOURCES;
    if let Some(manifest) = part(&mut archive, "__source/manifest.json", &mut left)
        && let Ok(manifest) = serde_json::from_slice::<Manifest>(&manifest)
    {
        for (path, name) in manifest.files {
            let source = part(&mut archive, &name, &mut left);
            if let Some(source) = source.and_then(|source| String::from_utf8(source).ok()) {
                sources.insert(path, source);
            }
        }
    }
    let is_program =
        |name: &&str| name.contains("/Contents/Resources/DWARF/") && !name.ends_with('/');
    let name = match archive.index_for_name("dwarf") {
        Some(_) => "dwarf".to_owned(),
        None => archive.file_names().find(is_program)?.to_owned(),
    };
    let program = part(&mut archive, &name, &mut MAX_PROGRAM.clone())?;
    drop(archive);
    let objects = Archive::parse(&program).ok()?;
    let mut objects: Vec<_> = objects.objects().filter_map(Result::ok).collect();
    // A file for several processors: exceptions come from phones, not from simulators.
    objects.sort_by_key(|object| !object.arch().name().starts_with("arm64"));
    let mut converter = SymCacheConverter::new();
    converter.add_transformer(Readable::default());
    converter.process_object(objects.first()?).ok()?;
    let sources = serde_json::to_vec(&sources).ok()?;
    Quick::start(data, Quick::PROGRAM, &sources).ok()?;
    converter.serialize(data).ok()
}

/// Of an archive. What it says about sizes may be wrong.
fn part(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    name: &str,
    left: &mut usize,
) -> Option<Vec<u8>> {
    let file = archive.by_name(name).ok()?;
    let mut data = vec![];
    let result = file.take(*left as u64 + 1).read_to_end(&mut data);
    let rest = left.checked_sub(data.len());
    *left = rest.unwrap_or(0);
    result.ok()?;
    rest.map(|_| data)
}

fn memory() -> u64 {
    let container = std::fs::read_to_string("/sys/fs/cgroup/memory.max");
    let container = container.ok().and_then(|text| text.trim().parse().ok());
    container.map_or(MEMORY, |all: u64| (all / 5 * 3).min(MEMORY))
}

fn command() -> std::io::Result<Command> {
    // Also after an update has replaced the file.
    let program = match cfg!(target_os = "linux") {
        true => "/proc/self/exe".into(),
        false => std::env::current_exe()?,
    };
    let mut command = Command::new(program);
    command.env_clear();
    #[cfg(not(test))]
    command.arg(COMMAND);
    #[cfg(test)]
    command
        .args([
            "--exact",
            "--ignored",
            "--nocapture",
            "reader::tests::reader",
        ])
        .env(COMMAND, "1");
    Ok(command)
}

/// The quick form of a file, as [`Quick`] says. A script and its map are one text after the other.
pub async fn read(kind: u8, file: Vec<u8>) -> Result<Vec<u8>, &'static str> {
    let (time, failed, too_long) = match kind {
        Quick::SCRIPT => (
            TIME,
            "The source map cannot be read",
            "The source map takes too long to read",
        ),
        Quick::PROGUARD => (
            LONG_TIME,
            "The ProGuard mapping cannot be read",
            "The ProGuard mapping takes too long to read",
        ),
        _ => (
            LONG_TIME,
            "The symbols cannot be read, or there is too little memory for them",
            "The symbols take too long to read",
        ),
    };
    let work = async {
        let mut reader = command()?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let (Some(mut input), Some(output)) = (reader.stdin.take(), reader.stdout.take()) else {
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        };
        let mut data = vec![];
        let mut output = output.take(MAX_ANSWER + 1);
        let give = async move {
            // It may end before it has read everything.
            let _ = input.write_all(&[kind]).await;
            let _ = input.write_all(&file).await;
        };
        let ((), taken) = tokio::join!(give, output.read_to_end(&mut data));
        taken?;
        drop(output);
        Ok((reader.wait().await?, data))
    };
    let (status, mut data) = match tokio::time::timeout(time, work).await {
        Err(_) => return Err(too_long),
        Ok(Err(error)) => {
            tracing::error!(%error, "the reader of source maps does not start");
            return Err(failed);
        }
        Ok(Ok(done)) => done,
    };
    if data.len() as u64 > MAX_ANSWER {
        return Err("The symbols are too large");
    }
    let start = data.windows(START.len()).position(|part| part == START);
    let start = start.filter(|_| status.success()).ok_or(failed)?;
    data.drain(..start + START.len());
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbols::{Map, pack};

    /// Not a test: the others start it as their reader.
    #[test]
    #[ignore = "it is the reader of the other tests"]
    fn reader() {
        if std::env::var_os(COMMAND).is_some() {
            std::process::exit(i32::from(answer().is_none()));
        }
    }

    #[test]
    fn names_of_functions() {
        let mut names = Readable::default();
        for _ in 0..2 {
            let name = names.read("_ZN4shop4cartEi");
            assert_eq!(name.unwrap(), "shop::cart\nshop::cart(int)");
        }
        assert_eq!(names.read("_RNvC1a1b").unwrap(), "a::b");
        assert_eq!(names.read("cart"), None);
    }

    #[tokio::test]
    async fn code_that_is_nested_too_deep() {
        const MAP: &str = r#"{"version":3,"sources":["a.js"],"names":[],"mappings":"AAAA"}"#;
        let n = 200_000;
        let scripts = [
            "a+".repeat(n) + "a",
            "(".repeat(n),
            "!".repeat(n) + "a",
            "if(a)b;else ".repeat(n) + "c",
            "a?b:".repeat(n) + "c",
            "[".repeat(n) + &*"]".repeat(n),
        ];
        // What comes out does not matter, as long as this process is still here.
        for script in scripts {
            let _ = Map::read(pack(&script, MAP).unwrap().into()).await;
        }
        assert!(Map::read(pack("a()", MAP).unwrap().into()).await.is_ok());
    }
}
