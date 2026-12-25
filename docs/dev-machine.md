# Build machine

Builds and tests run in the WSL distro `rewrite` (Ubuntu 24.04), as user `dev`.
Your worktree on Windows stays the source of truth. The scripts are in
`tools/dev`; the distro runs the installed copy through one command, `dev`.

## Build and test
From your worktree, the same line in PowerShell and Git Bash:

    wsl -d rewrite -e dev run a . -- cargo nextest run

This locks lane `a`, waits for a slot, syncs the worktree, sets the lane's
environment and runs the command in `/home/dev/lanes/a/src`. Its exit code comes
back. The job builds what is in your worktree when it starts, not when you typed
the command.

- Lane: `a` to `h`, or a name with the base port from your brief: `phase2:21000`.
- Path: `.`, `C:\...` or `C:/...`. In Git Bash do not pass `/mnt/c/...`, it gets
  rewritten.
- For shell syntax use `-- bash -c '...'`. Always write `-e` after
  `wsl -d rewrite`; without it a shell expands your arguments first.
- Job needs more than 5 GB of RAM: `dev run --mem 8 a . -- cargo build --release`.

One command at a time per lane. A second `run` or `sync` on a busy lane says so
and waits, without taking a slot. `lane-clean` refuses a busy lane.

The sync compares file contents (about 1 s per 400 files). It goes one way and deletes files that are not in the worktree. It keeps
`/target` and every `node_modules`. Other files made in the distro disappear at
the next sync, such as `dist/` or a new `Cargo.lock`. To keep a lock file, copy
it to your worktree:

    wsl -d rewrite -e cp /home/dev/lanes/a/src/Cargo.lock .

## Commands
All start with `wsl -d rewrite -e`.

| Command | What it does |
|---|---|
| `dev run [--mem GB] <lane> <worktree> -- <cmd>` | lane lock, slot, sync, environment, command |
| `dev sync <lane> <worktree>` | only the sync |
| `dev lane-env <lane>` | print the exports; inside the distro: `eval "$(dev lane-env a)"` |
| `dev slot [--mem GB] [--lane NAME] -- <cmd>` | run a command in a slot |
| `dev slot --status` | who holds a slot, who waits, how long and why |
| `dev lane-db <lane> create\|reset\|drop` | Postgres and ClickHouse database `lane_<lane>` |
| `dev lane-clean <lane>` | delete the lane's files, databases, containers and volumes |
| `dev shared up\|status` | start or check the shared databases |
| `dev shared down` | stop them for every lane; the orchestrator does this |
| `dev watch-load` | wait, and exit 1 with a reason when the machine is overloaded |
| `dev watch-load --once` | print one snapshot |
| `dev test [group...]` | test these scripts, about 30 s; safe while others work |

## Slots and memory
At most 4 jobs run at once, with low priority and 7 build jobs or test threads
each. A job starts only if Windows keeps 10 GB free after its allowance (5 GB,
or `--mem`, or `SLOT_MEM_GB`). For the first 3 minutes of a running job, the part
of its allowance it does not use yet counts as taken. Otherwise the job waits;
running jobs are never killed for memory. Memory that WSL holds but does not use
counts as free. A job over 3 GB that does not fit lets smaller ones pass for 10
minutes. If Windows does not answer, the check uses WSL's own free memory and logs
that to `/home/dev/state/slot/slot.log`.
`--mem` above what WSL has (30 GB) is refused.

- A slot frees itself when its holder dies, also after `kill -9`. What the job
  left running is ended by the next job, `slot --status` or `lane-clean`.
- Every process a job starts is killed when it ends, also with `setsid` or
  `timeout`. Start servers and tests in one command. Containers are not affected.
- When the last job ends, or while a job waits for memory, the page cache goes
  back to Windows, within about 30 s. All WSL distros share that cache, so the
  others read from disk again for a moment.

## Load alarms
`dev watch-load` exits 1 with a reason when:
- Windows has under 8 GB free RAM for 5 minutes, or cannot be asked for 5 minutes
- the machine swaps heavily for 3 minutes
- the kernel killed a process because the whole machine or a distro ran out of
  memory (a container over its own limit only gives a warning)
- a job has waited over 15 minutes for a slot
- C: has under 150 GB free

## Virtual machines on Cubicle
Rounds, and whatever is heavy, run on rented Linux VMs of cubicle.sh, called Boxes. In Git Bash:

    tools/round build <commit> [job...]
    tools/dev/box-run --size large a . -- cargo nextest run -p app-flags

Lane, path and command are as in `dev run`, and the exit code comes back. boat.dev is not used any more,
since 25 December 2026. Of its scripts only `boat-setup` still has a use, for the snapshot.

| `--size` | CPUs | Memory | Disk | An hour |
|---|---|---|---|---|
| `small` | 2 | 4 GB | 40 GB | $0.012 |
| `default`, also without `--size` | 4 | 8 GB | 40 GB | $0.024 |
| `large` | 8 | 16 GB | 80 GB | $0.048 |

`default` is for test parts, `large` for the release images, big builds, load tests and much data, `small` for what
waits or uses one core. Never `xlarge`. A CPU costs the same in each, and a start costs nothing.

**One Box for each job, deleted at its end**, also after a failure. At most 6 are on at a time, counting every Box whose
name begins with `re-posthog`; more jobs wait in line. All jobs together may cost $5. Only the orchestrator raises that,
by writing a number to `~/.cubicle-usage/re-posthog/limit`. If `box-run` itself is killed, its Box ends with the command
and is paused 5 minutes later, which is free; the next `box-run` deletes it.

| Command | What it does |
|---|---|
| `box-run [--size S] [--minutes N] [--save PATH] <lane> <worktree> -- <cmd>` | run on a Box; `--minutes` is the time limit of the command, 60 if not given |
| `box-run --status` | what runs and waits, the last jobs, and what all of it cost |
| `box-run --prepare <worktree>` | make the snapshot anew |

- Exit codes that are not those of the command: 124, its time was over; 137, out of memory, and then all of the job was
  ended at once; 3, the Box or the connection failed, or the money is used up.
- The output is shown while the job runs, without lines of packed files, and all of it is kept as
  `~/.cubicle-usage/re-posthog/logs/<time>-<lane>.out` and `.err`. `jobs.log` beside it has a line for each job: end,
  lane, size, seconds, exit code, dollars, cores, memory, the least room on the disk, the % of its CPU time that others took (steal), commit, Box.
  The seconds are those of the Box, with its start and its deletion.
- It sends what is in the worktree, as `dev run` does: what git tracks or does not ignore, without `.git`. The commit is in
  `jobs.log`, with `+changes` if the worktree had any. `tools/round` sends exactly the commit. Untracked files
  named like credentials are refused. No secret and no real data goes to a Box, and none belongs in a command: everyone
  in the account can read commands for 7 days.
- Files made on the Box do not come back. Print what you need, or pack it as `tools/round` does. Cubicle cuts what
  it shows live at 64 MB; the kept files are complete.
- All lanes use the folder `/home/dev/lanes/vm` there, and `/home/dev/lanes/<lane>` points to it. Cargo builds without
  its files for a next build (`CARGO_INCREMENTAL=0`), since a Box builds once.

### The snapshot
Jobs start from the newest snapshot named `re-posthog-box-<time>`, saved without memory. It has the image `debian-cloud`
(Debian 12 with Docker), all that `boat-setup` installs, Playwright with Chromium, uv, the images that tests
and the Dockerfile name, the shared databases, the packages of cargo and pnpm, the built dependencies for each set of crates
in `tools/round`, our own crates in sccache, and the dependencies of both release images in the builder.
It holds no secret and no data. Making it takes 40 minutes and 2 cents.

Make it anew after a change of `Cargo.lock` or a `Cargo.toml` (the version too, for the release images), of
`web/pnpm-lock.yaml`, of an image or of a tool. An old one still works, it is only slower. The new one replaces the old one.
`box-setup` prepares the Box, `box-warm` fills the caches, `box-job` runs each job.

### What does not work there
- **A release image on `small` or `default`.** Their disk has 40 GB, so `box-job` deletes what the snapshot keeps for the
  builder there, 8 GB: tests need the room. The server takes no events with less than 5 GB free, and then tests fail
  with a 503. `box-job` says so when a job had less than 6 GB left. Much data needs `large` too.
- **Commands of Cubicle for long jobs.** They end when its service restarts, and the connection breaks when a job is silent
  for minutes. So jobs run as a service of the Box, and `box-run` follows them and connects again.
- **Deleting a Box right after its snapshot** is refused for some minutes, while the snapshot is stored. `box-run` tries again.
- **More room or CPUs for a Box that is there.** Each job says its size at the start.
- **A second job on the same Box**, to build on what the first one built. Put both into one command.

cgroup limits, networks of Docker, Docker within a container, loop disks and programs for arm64 under emulation work.

## Shared databases
| | Address | Login | Image |
|---|---|---|---|
| Postgres | 127.0.0.1:15432 | dev / dev | `postgres:18.7-trixie` |
| ClickHouse | 127.0.0.1:18123 (HTTP), 19000 (native) | dev / dev | `clickhouse/clickhouse-server:26.8.72.6` (LTS) |

`compose.yaml` pins both by digest. The addresses also work from Windows.
`lane-env` sets `DATABASE_URL`, `CLICKHOUSE_URL`, `CLICKHOUSE_NATIVE_PORT`,
`CLICKHOUSE_USER`, `CLICKHOUSE_PASSWORD` and `CLICKHOUSE_DATABASE`. Run
`dev shared up` first; it is safe to repeat. After a Windows restart run it again.

WSL stops an idle distro after about 15 s, containers included. `shared up` keeps
it running until `shared down`. Without it, your containers only live as long as a
`wsl` command is running.

## Your own containers
Every container and volume needs these labels, and every container a memory limit:

    docker run --label job=rewrite --label lane=a --memory 1g ...

`lane-clean` finds them by these labels. It does not remove Docker networks; use
`docker compose down` for those.

All WSL distros share one network and one firewall, and another distro runs its
own Docker. Ours therefore uses its own bridge `rwdocker0` and the addresses
10.210.0.0/15, with Docker's firewall handling switched off. `rewrite-net` adds
our own rules: containers reach the internet and each other, never a container of
another distro, and the other way round. Do not change
`/etc/docker/daemon.json`, restart another Docker, or touch `docker0`. Publish
ports on 127.0.0.1 only.

arm64 images run through emulation. Its registration lives in the kernel, so it
applies to every distro until Windows restarts WSL.

## Rust builds
Each lane has its own target directory. All lanes share the crates in sccache
(40 GB). Your workspace crates build incrementally in debug mode and are not
cached. The linker is rust-lld, Rust's default.

## Installed versions (2026-12-22)
Rust 1.100.1 with clippy and rustfmt, sccache 0.22.0, cargo-nextest 0.9.154,
sqlx-cli 0.9.1, mold 2.30.0, lld and clang 18.1.3, cmake 3.28.3, protoc 3.21.12,
Node 26.15.1, pnpm 12.30.1, Playwright 1.66.1 (Chromium build 1260), Python
3.12.3, uv 0.14.0, jq 1.7, rsync 3.2.7, shellcheck 0.9.0, Docker 29.10.2, Compose
5.8.1, buildx 0.39.1, containerd 2.4.3.

A project's `@playwright/test` must be 1.66.1 too, or it looks for another browser.

## Rebuild from scratch
In PowerShell, from the repository root:

    wsl --install Ubuntu-24.04 --name rewrite --location C:\Users\user\rewrite\wsl --no-launch
    wsl -d rewrite -u root -e bash tools/dev/provision.sh
    wsl --manage rewrite --set-default-user dev

Run the second line again after changing anything in `tools/dev`; that installs the
new scripts in one step, without changing scripts that are running. It never
restarts a service while a slot is held or a container runs. It then says what is
not applied and exits 3; run it again later. `provision.sh` pins the versions, except for apt packages.
