"""Build the SDK oracle from a scratch copy of PostHog's MIT `rust/` workspace.

    python build.py --ref <posthog checkout> --work <scratch dir> [--no-build]

The reference checkout is only read (`git archive`). Only `rust/` and `proto/` are exported, which are
MIT licensed and have no `ee/` directory; the script stops if one ever appears.
Two patches are applied to the copy: the pyroscope/jemalloc profiler is replaced by a no-op (it only costs
build time), and capture v1, which reads the wall clock directly, gets a settable clock. Neither changes how requests
are handled. The flags server is built without any patch to its own crate.
Linux only (PostHog's `lifecycle` crate needs Unix signals). In the `rewrite` distro:

    dev slot --lane sdk-oracle -- python3 build.py --ref /mnt/c/.../ref/posthog --work ~/lanes/sdk-oracle
"""
import argparse, io, os, pathlib, shutil, subprocess, tarfile

SHA = "91bf421c3992a75773e7b2a5194978f76b57fa22"
HERE = pathlib.Path(__file__).resolve().parent
PROFILER = '''use envconfig::Envconfig;

#[derive(Envconfig, Clone, Debug, Default)]
pub struct ContinuousProfilingConfig {
    #[envconfig(default = "false")]
    pub continuous_profiling_enabled: bool,
    #[envconfig(default = "false")]
    pub continuous_profiling_memory_enabled: bool,
    #[envconfig(default = "")]
    pub pyroscope_server_address: String,
    #[envconfig(default = "")]
    pub pyroscope_application_name: String,
    #[envconfig(default = "100")]
    pub pyroscope_sample_rate: u32,
}

impl ContinuousProfilingConfig {
    pub fn start_agent(&self) -> Result<Option<()>, std::convert::Infallible> {
        Ok(None)
    }
}
'''


CLOCK = '''
/// Added by the SDK oracle: the clock of capture v1.
pub static ORACLE_NOW: std::sync::Mutex<Option<DateTime<Utc>>> = std::sync::Mutex::new(None);
pub fn oracle_now() -> DateTime<Utc> {
    ORACLE_NOW.lock().unwrap().unwrap_or_else(Utc::now)
}
'''


def append(path, marker, text):
    if marker not in path.read_text(encoding="utf-8"):
        with path.open("a", encoding="utf-8", newline="\n") as f:
            f.write(text)


def sub(path, old, new):
    text = path.read_text(encoding="utf-8")
    if old not in text and (not new or new in text):
        return  # already patched by an earlier run
    assert old in text, f"{path}: expected text not found: {old}"
    path.write_text(text.replace(old, new, 1), encoding="utf-8", newline="\n")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--ref", required=True)
    p.add_argument("--work", required=True)
    p.add_argument("--no-build", action="store_true")
    a = p.parse_args()
    work = pathlib.Path(a.work).resolve()
    rust = work / "rust"
    if not (work / "proto").exists():
        work.mkdir(parents=True, exist_ok=True)
        tar = subprocess.run(["git", "-c", "safe.directory=*", "-C", a.ref, "archive", SHA, "rust", "proto"], check=True, stdout=subprocess.PIPE).stdout
        tarfile.open(fileobj=io.BytesIO(tar)).extractall(work, filter="data")
    geoip = work / "share/GeoLite2-City.mmdb"
    if not geoip.exists():
        # The flags server does not start without a GeoIP database. This is MaxMind's small test file.
        packed = subprocess.run(["git", "-c", "safe.directory=*", "-C", a.ref, "show", SHA + ":nodejs/tests/assets/GeoLite2-City-Test.mmdb.br"], check=True, stdout=subprocess.PIPE).stdout
        plain = subprocess.run(["node", "-e", "process.stdout.write(require('zlib').brotliDecompressSync(require('fs').readFileSync(0)))"], input=packed, check=True, stdout=subprocess.PIPE).stdout
        geoip.parent.mkdir(exist_ok=True)
        geoip.write_bytes(plain)
    if any(d.is_dir() for top in ("rust", "proto") for d in (work / top).rglob("ee")):
        raise SystemExit("refusing to build: found an ee/ directory")
    if "sdk-oracle" not in (rust / "Cargo.toml").read_text(encoding="utf-8"):
        sub(rust / "Cargo.toml", "members = [", 'members = [\n  "sdk-oracle",')
    sub(rust / "common/continuous_profiling/Cargo.toml",
        '\npyroscope = { version = "2", features = ["backend-pprof-rs", "backend-jemalloc"] }', "")
    (rust / "common/continuous_profiling/src/lib.rs").write_text(PROFILER, encoding="utf-8", newline="\n")
    append(rust / "capture/src/time.rs", "ORACLE_NOW", CLOCK)
    sub(rust / "capture/src/v1/context.rs", "server_received_at: Utc::now(),", "server_received_at: crate::time::oracle_now(),")
    shutil.copytree(HERE / "src", rust / "sdk-oracle/src", dirs_exist_ok=True)
    shutil.copy(HERE / "Cargo.toml", rust / "sdk-oracle/Cargo.toml")
    if a.no_build:
        return
    env = {**os.environ, "SQLX_OFFLINE": "true", "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS", "7")}
    env.setdefault("CARGO_TARGET_DIR", str(work / "target"))
    # Low priority: this is a heavy job on a shared machine.
    subprocess.run(["cargo", "build", "-p", "sdk-oracle", "-p", "feature-flags", "--bin", "sdk-oracle", "--bin", "feature-flags"], cwd=rust, env=env, check=True, preexec_fn=lambda: os.nice(10))
    print(pathlib.Path(env["CARGO_TARGET_DIR"]) / "debug" / "sdk-oracle")


main()
