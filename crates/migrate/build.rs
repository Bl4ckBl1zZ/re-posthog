//! Gives the program a hash of its own sources: `check` goes on with an interrupted run
//! only if the same code has begun it.

use std::path::Path;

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

fn main() -> std::io::Result<()> {
    let mut sum = 0xcbf2_9ce4_8422_2325;
    hash(Path::new("src"), &mut sum)?;
    println!("cargo::rerun-if-changed=src");
    println!("cargo::rustc-env=MIGRATE_CODE={sum:016x}");
    Ok(())
}
