//! Gives the program a hash of its own sources: `check` goes on with an interrupted run
//! only if the same code has begun it. And a list of all texts in them, for `counts`.

use std::collections::BTreeSet;
use std::path::Path;

use proc_macro2::{TokenStream, TokenTree};
use serde_json::Value;
use syn::Lit;

/// Its warning is a finding of the check too.
const PLACES: &str = "../core/src/geoip.rs";
const LOOKS: &str = "../../web/src/features/insights/lost-looks.json";

fn hash(path: &Path, sum: &mut u64) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(path)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        if entry.file_type()?.is_dir() {
            hash(&entry.path(), sum)?;
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        // FNV-1a.
        for byte in name.bytes().chain(std::fs::read(entry.path())?) {
            *sum = (*sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    Ok(())
}

/// Every string literal, also those inside of macros.
fn texts(tokens: TokenStream, all: &mut BTreeSet<String>) {
    for token in tokens {
        match token {
            TokenTree::Group(group) => texts(group.stream(), all),
            TokenTree::Literal(literal) => {
                if let Lit::Str(text) = Lit::new(literal) {
                    all.insert(text.value());
                }
            }
            _ => {}
        }
    }
}

fn read_texts(path: &Path, all: &mut BTreeSet<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(path)? {
        let path = entry?.path();
        if path.is_dir() {
            read_texts(&path, all)?;
        } else if path.extension().is_some_and(|name| name == "rs") {
            read_file(&path, all)?;
        }
    }
    Ok(())
}

fn read_file(path: &Path, all: &mut BTreeSet<String>) -> std::io::Result<()> {
    let code: Result<TokenStream, _> = std::fs::read_to_string(path)?.parse();
    let code = code.map_err(|error| std::io::Error::other(error.to_string()))?;
    texts(code, all);
    Ok(())
}

/// `TrendsFilter.legendPosition` and what it is, as the check writes them.
fn read_looks(path: &Path, all: &mut BTreeSet<String>) -> std::io::Result<()> {
    let looks: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    for (owner, keys) in looks.as_object().into_iter().flatten() {
        for (key, look) in keys.as_object().into_iter().flatten() {
            all.insert(format!("{owner}.{key}"));
            all.extend(look["what"].as_str().map(str::to_owned));
        }
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let mut sum = 0xcbf2_9ce4_8422_2325;
    hash(Path::new("src"), &mut sum)?;
    let mut all = BTreeSet::new();
    read_texts(Path::new("src"), &mut all)?;
    read_file(Path::new(PLACES), &mut all)?;
    read_looks(Path::new(LOOKS), &mut all)?;
    let out = std::env::var_os("OUT_DIR").ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::write(
        Path::new(&out).join("texts.json"),
        serde_json::to_string(&all)?,
    )?;
    println!("cargo::rerun-if-changed=src");
    println!("cargo::rerun-if-changed={PLACES}");
    println!("cargo::rerun-if-changed={LOOKS}");
    println!("cargo::rustc-env=MIGRATE_CODE={sum:016x}");
    Ok(())
}
