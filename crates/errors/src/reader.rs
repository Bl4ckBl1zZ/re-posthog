//! Reads source maps in a process of its own. The parser of scripts goes deeper with every
//! nesting of the code, and anybody can name a script to read: one that is made for it ends
//! the process, and that must not be the server.

use std::io::{Read as _, Write as _};
use std::process::{ExitCode, Stdio};
use std::time::Duration;

use rustix::process::{Resource, Rlimit, setrlimit};
use symbolic::sourcemapcache::{SourceMapCache, SourceMapCacheWriter};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::process::Command;

use crate::symbols::script_and_map;

/// What the program is started with to be the reader.
pub const COMMAND: &str = "read-source-map";

const TIME: Duration = Duration::from_secs(20);
/// Or less, if the container has less: this process should end before all of its memory is
/// used, as the server is in there too.
const MEMORY: u64 = 2 << 30;
/// Of the answer, which the server holds in its memory.
pub const MAX_ANSWER: u64 = 160 << 20;
/// Comes before the answer.
const START: &[u8] = b"\0source map\0";
const FAILED: &str = "The source map cannot be read";

/// The whole life of the reader: a script and its map on standard input, and the quick form
/// of them on standard output.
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
    limit(Resource::Cpu, TIME.as_secs())?;
    limit(Resource::Core, 0)?;
    // Without memory this process is the one to end.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    let mut plain = vec![];
    std::io::stdin().read_to_end(&mut plain).ok()?;
    let (script, map) = script_and_map(&plain).ok()?;
    drop(plain);
    let writer = SourceMapCacheWriter::new(&script, &map).ok()?;
    let mut data = START.to_vec();
    writer.serialize(&mut data).ok()?;
    let mut out = std::io::stdout().lock();
    out.write_all(&data).ok()?;
    out.flush().ok()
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

/// The quick form of a script and its map, which are packed as one text after the other.
pub async fn read(plain: Vec<u8>) -> Result<Vec<u8>, &'static str> {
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
            let _ = input.write_all(&plain).await;
        };
        let ((), taken) = tokio::join!(give, output.read_to_end(&mut data));
        taken?;
        drop(output);
        Ok((reader.wait().await?, data))
    };
    let (status, mut data) = match tokio::time::timeout(TIME, work).await {
        Err(_) => return Err("The source map takes too long to read"),
        Ok(Err(error)) => {
            tracing::error!(%error, "the reader of source maps does not start");
            return Err(FAILED);
        }
        Ok(Ok(done)) => done,
    };
    if data.len() as u64 > MAX_ANSWER {
        return Err("The source map is too large");
    }
    let start = data.windows(START.len()).position(|part| part == START);
    let start = start.filter(|_| status.success()).ok_or(FAILED)?;
    data.drain(..start + START.len());
    SourceMapCache::parse(&data).map_err(|_| FAILED)?;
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
