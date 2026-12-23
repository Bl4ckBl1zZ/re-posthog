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

## Virtual machines on boat.dev
A job can run on a rented Linux VM instead of a slot:

    wsl -d rewrite -e dev boat-run --size small a . -- cargo nextest run -p app-flags

Lane, path and command are as in `dev run`; the exit code comes back. A VM has
the same Rust, sccache, nextest, Node and pnpm, the same database images and
ports, and each lane has its own directory, target and databases. There are no
browsers and no arm64 emulation.

| `--size` | CPUs | Memory | Disk | An hour counts as |
|---|---|---|---|---|
| `small` | 2 | 4 GB | 51 GB | 0.5 |
| `default`, also without `--size` | 4 | 8 GB | 51 GB | 1 |
| `large` | 8 | 16 GB | 111 GB | 2 |

A CPU costs the same in each size. So take the smallest one that has the memory, and a
larger one only if the job then ends at least twice as fast. Small: everything that waits or
uses one or two cores, such as checks, web tests and a soak. Large: compiling the whole
workspace from nothing, or data that needs the disk. **A job that sets `CPUS=8` or 12 GB of memory, a
load test, or 90 million events must say `--size large`**: without a size it gets 4 CPUs, 8 GB and
51 GB of disk. Each job ends with what it used:

    used 0.4 of 2 cores on average, all of them 0 % of the time; at most 1172 of 3910 MB of memory, 24 GB of disk

Less than half of the cores and of the memory: take the next smaller size. All cores busy most of
the time, or processes killed for lack of memory: the next larger one.

Each VM runs one job at a time. The script picks a free VM of the size where the lane was
built before, else any free one, else it creates one. Each size has its own line, and a place that gets free goes to the size whose job has waited longest. **When a job
ends and none waits for a VM of its size, the VM is deleted at once**, with the build folder,
since it costs the same whether it works or not. `boat-run --watch`, which every call starts if it
does not run, finds what is left over by jobs that were killed.

| Command | What it does |
|---|---|
| `boat-run [--size S] <lane> <worktree> -- <cmd>` | run on a VM |
| `boat-run --status` | each VM with its size, minutes left, free disk space and job, who waits, VM hours used by all |
| `boat-run --usage [2026-12-23]` | for each lane and size: jobs, hours, dollars, the most cores, memory and disk, and if a smaller size would do |
| `boat-run --stop` | delete the idle VMs; none while a job waits for its size, except broken ones |
| `boat-run --stop --all` | delete all; refused with exit 3 while a job runs or waits |

Measured on master, 2026-12-22, without the wait for the VM:

| Whole workspace | clippy | nextest |
|---|---|---|
| Nothing built on that VM yet | 219 s | 171 s |
| New lane, crates in sccache | 76 s | 129 s |
| After an edit in `crates/core` | 8 s | 50 s |
| Nothing changed | 7 s | 23 s |

Those were VMs with 4 CPUs. A new VM is ready after about 30 s, and the source is sent in 10 to 45 s.

- A VM is made for 60 minutes. Every job sets them
  back to 60 when it starts. A job that outlasts its VM fails with exit 3. When its time is over,
  everything on it is gone.
- A build folder has 2 to 9 GB, and nothing deletes it before the VM. A VM with under 12 GB free gets no job
  and no more time, and is deleted when its job ends.
- If a VM's disk has under 1 GB free at any time during a job, the script says so,
  and a job that failed exits with 3 instead of its own code. Run it again.
- A job runs only on the source that was just sent; the VM checks its sha256.
- A file of more than 4 MB that git does not track, such as a built program, is sent once to each VM and kept there under its sha256.
  All jobs share our line for sending, so many jobs with the same big file are slow. Before a round:
  `boat-run --warm <worktree>` sends the big files of that worktree once and saves a VM with them, `rewrite-warm`, and new VMs start from it.
  After the round `boat-run --warm off` deletes it, since it holds our program. There is only this one saved VM.
- A VM whose setup did not end is deleted and gets no job. A creation that shows no VM takes a place for 5 minutes, its hour stays counted,
  and the answer of boat is printed.
- After a job, and again before the next one, `boat-clean` removes on the VM what the job left: processes, units,
  all containers, networks, volumes and loop disks. The shared databases are then made anew. Images, build folders and
  sccache stay. If something cannot be removed, or holds a port from 20000 to 29999, the VM is deleted
  and the job takes another. `tools/dev/test-clean` proves it on a real VM.
- Before a job, all cores of the VM are kept busy for 3 seconds. If others on its host take more than 20 % of that time
  (steal), the job takes another VM, twice at most. From 10 % during the job, the script says so at the end: do not compare such times.
  plan. The last 40 of the 345 are for the final round: from 305 on, only lanes in
  `/home/dev/state/boat/first` get a new VM or more time on one. If only the time promised to running VMs is in the way, these lanes wait for it. A line `<lane> <minutes>` (10 to 59) in `minutes` there promises less than an hour for a job known to be short; its VM lives no longer. The script refuses to start or extend a VM beyond these. The time that
  running VMs have left counts as used. If it cannot create one, the job waits for
  a VM that is there.
- All lanes use the folder `/home/dev/lanes/vm` on a VM, since cargo builds anew what comes from another
  path; `/home/dev/lanes/<lane>` points there.
- It sends only what git tracks or does not ignore, without `.git` and without
  nested repositories. It refuses untracked files named like credentials: `.env*`,
  `*.pem`, `*.key`, `credentials*.json`, `id_*`. `git add` a harmless one.
- `/home/dev/state/boat/vms-v2` lists the VMs it made and their hours, as boat.dev counts them. If `vms-v2` is
  missing, or a VM has our label but is not in it, the script refuses to do
  anything; tell the orchestrator. `provision.sh` makes the file on a new machine.
- `/home/dev/state/boat/max` with, for example, `16 6` changes the 12 and 4 without a new version, also for jobs that wait.
- Each VM has the labels `tracked=1` and `task=re-posthog`, and `boat-track` writes its start, end, cost
  and use to the log of the user's skill boat-dev, `C:\Users\user\.boat-usage\log.jsonl`. For all VMs of the
  account: `node ~/.claude/skills/boat-dev/scripts/track.mjs report`.
- `jobs.log` beside it has a line for each job, also for those that were cancelled or lost their VM: when,
  lane, size, seconds, exit code, seconds billed, cores used on average, % of the time with all
  cores busy, most memory and disk in MB, processes killed for lack of memory, VM, and `ended`,
  `cancelled` or `lost`, and the % of its CPU time that others took. `-` is not known. Lines from before 23 December, 15:30, end after the exit code.
- A `pending-` line in `vms-v2` is a creation whose VM is not known yet. It counts as a VM
  and an hour. The next call finds the VM by its name; if none shows up, the line
  goes away after 65 minutes.
- Old copies of `boat-run`, for one VM, refuse to work since they look for the file
  `vms`. Do not make it again; use `dev boat-run`.
- Files made on the VM do not come back. Print what you need.
- A VM accepts connections from boat only. That also blocks `boat push` and
  `boat files`, so the script sends files through `boat exec`.
- Never use `boat` by hand on a VM without the label `job=rewrite` (large) or `job=rewrite-sized` (the others).
  They have two labels because versions of the script from before the sizes take every VM with the first one for large.
- At the end of the whole job nothing may be left with either label: `dev boat-run --stop --all`, then
  `boat list --all --label job=rewrite` and the same with `job=rewrite-sized` must both be empty.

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
