//! `GEOIP_FILE` is a database of places to compile into the server: the image has one. As a
//! part of the program it stays on the disk, and only what is looked at gets into memory.

fn main() {
    println!("cargo::rerun-if-env-changed=GEOIP_FILE");
    println!("cargo::rustc-check-cfg=cfg(built_in_places)");
    if let Some(file) = std::env::var("GEOIP_FILE")
        .ok()
        .filter(|file| !file.is_empty())
    {
        println!("cargo::rerun-if-changed={file}");
        println!("cargo::rustc-env=GEOIP_FILE={file}");
        println!("cargo::rustc-cfg=built_in_places");
    }
}
