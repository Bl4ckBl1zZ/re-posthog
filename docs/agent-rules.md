# Rules for every agent

Read this before starting. Your brief wins where it is more specific.

## Code and ownership
- Edit only the files your brief says you own. Need a change to a contract,
  schema, migration number, root `Cargo.toml` or a lockfile? Say so in your
  report; the orchestrator makes it.
- Code against merged contracts and fakes, never another unmerged branch.
- PostHog is a behavioural reference, at `C:\Users\user\rewrite\ref\` (read
  only, `ee/` deliberately absent). Never fetch, read, copy or port `ee/`.
  Do not port line by line. MIT Rust crates may be reused with their notice.
- Never use production data, credentials or customer details. Do not call the
  PostHog MCP server or any live PostHog instance. Fixtures are synthetic.
- Never weaken, skip or delete a test to get green. A bug fix starts with a
  failing test.
- Never run a dev server (`vite dev` etc.). Test built output.
- Do not start sub-agents.

## Working in the workspace
- Contracts are traits in `crates/core`, with fakes in `app_core::testing`.
  `testing::context()` gives a context of fakes with teams 1, 2 and 3; team 3 is a
  second environment of team 1's project. `testing::seed(&context)` applies the
  schemas and adds rows for them, `testing::new_team(&context)` adds a team that no
  other test uses. After a schema change on master: `dev lane-db <lane> reset`.
- Your crate exports `routes()`, `jobs()` and `run()`, which the server calls. See
  `core::context`. Routes must not set a fallback. SDK paths need a version with
  and without a trailing slash.
- Environment variables are read in `core::config` only. Need another one? Report it.
- Encrypt stored secrets with `context.secrets`. Queries that users write or shape
  go through `context.clickhouse_read`.
- Dependencies are in the root `Cargo.toml` and most are already in your crate. If
  you need another one, add it locally, go on, and list it in your report.
- Do not commit changes to `Cargo.lock`, `web/openapi.json` or `schema.d.ts`; the
  orchestrator regenerates them.
- SQL: bind every value. `sqlx::query` with runtime checks, no compile-time macros,
  since those need a database to build.
- Every query on team data filters by team. Tests cover success, invalid input,
  missing credentials, and another team's id.
- Never log tokens, keys, e-mail addresses or event properties.

## Machine
- Source of truth: your git worktree on Windows. Build in the WSL distro
  `rewrite`, as user `dev`, in a Linux copy under `/home/dev/lanes/<lane>`.
  Never build under `/mnt/c`. The command that syncs, takes a slot and runs is in
  [dev-machine.md](dev-machine.md). Read that page first.
- Heavy jobs (Rust builds, full suites, browser tests, reference PostHog) must
  hold one of 4 slots, run at low priority, and use `CARGO_BUILD_JOBS=7`.
  Release the slot as soon as the job ends.
- Keep a slot job under about 4 minutes, since many lanes share 4 slots. Split long
  ones: few random cases while you work and the full number once at the end, one or
  two planted bugs per job. Waiting and idle measurements need no slot.
- No emulated arm64 runs. The orchestrator tests arm64 for all lanes together.
- One target directory per lane, shared sccache.
- Shared test Postgres and ClickHouse: use only your lane's database. Crash and
  migration tests use their own containers.
- Containers use Docker Engine inside the `rewrite` distro, never Docker
  Desktop. Every container and volume needs label `job=rewrite` and containers
  need a memory limit.
- Never stop, delete or prune anything this job did not create. No
  `docker system prune`, no `wsl --shutdown`, no changes to other distros.
- For what is too heavy for a slot: `tools/dev/box-run` in Git Bash, a VM of Cubicle for each job, see
  [dev-machine.md](dev-machine.md#virtual-machines-on-cubicle). Never delete a Box or snapshot that it did not
  make. boat.dev is not used any more.

## Ports
| Use | Ports |
|---|---|
| Shared Postgres / ClickHouse HTTP / native | 15432 / 18123 / 19000 |
| Lane A..H | 20000, 20100, ... 20700 (100 each) |
| Phase 2 and later | assigned in the brief, from 21000 |

Lane databases are named `lane_<letter>`.

## Report
End with a detailed summary: branch, commit SHA, what you did, exact test
commands with their real output, decisions, and known gaps or anything you did
not verify. Commit on your branch and push it. Do not merge.
