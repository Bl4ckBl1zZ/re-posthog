//! `analytics selftest`: does this program work on this machine? For the first start on a
//! new server. It reads no settings, opens no connection and writes no file.

use std::fmt::Write as _;

use anyhow::{Context as _, ensure};
use app_core::secrets::Secrets;
use sha2::{Digest as _, Sha256};

/// `analytics --version`
pub fn version() -> String {
    format!(
        "analytics {} ({}), {}-{}",
        env!("CARGO_PKG_VERSION"),
        crate::commit(),
        std::env::consts::ARCH,
        std::env::consts::OS
    )
}

/// What was tested, one line each. Anything that does not work is an error, or ends the
/// process: a program for a newer processor gets a signal.
pub fn run() -> anyhow::Result<String> {
    let mut out = version() + "\n";
    #[cfg(unix)]
    writeln!(out, "page size: {} bytes", rustix::param::page_size())?;
    writeln!(out, "processors: {}", std::thread::available_parallelism()?)?;

    // The memory allocator was built for a largest page size.
    let threads: Vec<_> = (0..8_usize)
        .map(|n| {
            std::thread::spawn(move || {
                let parts = (1..2000).map(|size| vec![(size % 251) as u8; size * 8 + n]);
                let parts: Vec<Vec<u8>> = parts.collect();
                parts.iter().map(Vec::len).sum::<usize>()
            })
        })
        .collect();
    for (n, thread) in threads.into_iter().enumerate() {
        let sum = thread.join().ok().context("a thread ended")?;
        ensure!(sum == 1999 * 1000 * 8 + 1999 * n, "memory: {sum}");
    }
    writeln!(out, "memory and threads: ok")?;

    let hash = Sha256::digest(b"abc");
    let expected = [0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea];
    ensure!(hash[..8] == expected, "SHA-256: {hash:x?}");
    let secrets = Secrets::new("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")?;
    let text = "a text of the self test ".repeat(1000);
    let sealed = secrets.seal_text("selftest", &text);
    ensure!(
        sealed != text && secrets.open_text("selftest", &sealed)? == text,
        "encryption"
    );
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .context("TLS")?;
    writeln!(out, "encryption and TLS: ok")?;

    let paths = crate::openapi().paths.paths.len();
    ensure!(paths > 100, "only {paths} paths in the API");
    ensure!(crate::web::has_page(), "the web app is not in this program");
    writeln!(out, "API with {paths} paths, and the web app: ok")?;
    writeln!(out, "self test: ok. Nothing was read, written or called.")?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn works_here() {
        // The web app is not there in a build for tests.
        match super::run() {
            Ok(out) => assert!(out.contains("self test: ok")),
            Err(error) => assert_eq!(error.to_string(), "the web app is not in this program"),
        }
    }
}
