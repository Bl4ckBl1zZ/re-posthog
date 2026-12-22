//! The web app is embedded from `web/dist`. Rust-only builds work without it, but
//! a release must have it.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher as _;
use std::path::Path;
use std::{env, fs, io};

fn main() -> io::Result<()> {
    let dist = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/dist"));
    println!("cargo::rerun-if-changed={}", dist.display());
    println!("cargo::rerun-if-env-changed=ALLOW_MISSING_WEB_APP");
    fs::create_dir_all(dist)?;
    let release = env::var("PROFILE").as_deref() == Ok("release");
    let allowed = env::var_os("ALLOW_MISSING_WEB_APP").is_some();
    if release && !allowed && !dist.join("index.html").exists() {
        println!("cargo::error=web/dist is empty: run `pnpm --dir web build` first");
    }
    // Compiler caches cannot see that files were added, but they see this change.
    let mut hasher = DefaultHasher::new();
    hash(dist, dist, &mut hasher)?;
    println!("cargo::rustc-env=WEB_APP_HASH={:016x}", hasher.finish());
    Ok(())
}

fn hash(root: &Path, directory: &Path, hasher: &mut DefaultHasher) -> io::Result<()> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(directory)? {
        paths.push(entry?.path());
    }
    paths.sort();
    for path in paths {
        // Relative, so that the same files give the same hash in any folder.
        let name = path.strip_prefix(root).unwrap_or(&path);
        hasher.write(name.as_os_str().as_encoded_bytes());
        if path.is_dir() {
            hash(root, &path, hasher)?;
        } else {
            hasher.write(&fs::read(&path)?);
        }
    }
    Ok(())
}
