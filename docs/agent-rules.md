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

## Machine
- Source of truth: your git worktree on Windows. Build in the WSL distro
  `rewrite`, as user `dev`, in a Linux copy under `/home/dev/lanes/<lane>`.
  Never build under `/mnt/c`. Sync before each build. Tools are in `tools/dev`.
- Heavy jobs (Rust builds, full suites, browser tests, reference PostHog) must
  hold one of 4 slots, run at low priority, and use `CARGO_BUILD_JOBS=7`.
  Release the slot as soon as the job ends.
- One target directory per lane, shared sccache.
- Shared test Postgres and ClickHouse: use only your lane's database. Crash and
  migration tests use their own containers.
- Containers use Docker Engine inside the `rewrite` distro, never Docker
  Desktop. Every container and volume needs label `job=rewrite` and containers
  need a memory limit.
- Never stop, delete or prune anything this job did not create. No
  `docker system prune`, no `wsl --shutdown`, no changes to other distros.
- Do not use boat.dev; the orchestrator decides on overflow.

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
