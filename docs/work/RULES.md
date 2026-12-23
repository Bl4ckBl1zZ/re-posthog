# How we work now (since 2026-12-23 02:00)

Speed first. No pull requests, no waiting for CI, no review rounds, no planted bugs, no soak runs.

- Work in your worktree on a branch from `origin/master`. When it compiles and the tests of
  your own part pass, run `git pull --rebase origin master` and `git push origin HEAD:master`.
  Push small and often. Nobody approves it.
- Conflicts in `Cargo.lock`, `web/openapi.json`, `web/src/api/schema.d.ts`: take either side, then
  regenerate (`tools/generate-api`) and commit. You may add dependencies and routes yourself.
- Edit files outside your part only if you must, and keep it small.
- Migrations: use the number you were given.
- Write the tests that show the feature works (success, bad input, no access, other project).
  Run only the tests of your own part. If a test of somebody else fails, say so and go on.
- One heavy job at a time per lane: `wsl -d rewrite -e dev run --mem 3 <lane> <worktree> -- <cmd>`.
- Never touch production, never put real data or secrets into the repo, never read or copy `ee/`.
  Delete only what you made. Never run the dev server.
- Report in a few lines: what works, what does not.

## Start
`git fetch origin && git checkout -b <name> origin/integrate`. Once `origin/master` contains it (it
has `crates/api/src/server.rs`), use master. Until then push your finished work to integrate:
`git pull --rebase origin integrate && git push origin HEAD:integrate`. Do not hold it back. `crates/api/tests/server.rs` runs the whole server.

## Numbers for migrations
Postgres: 0010 copy of app data; 0011 definitions; 0012 insights;
0013 destinations; 0014 error tracking; 0015 surveys; 0016 experiments; 0017 web analytics;
0018 recordings; 0019 accounts; 0020 logs; 0021 AI; 0022 cohorts,
actions; 0023 dashboards; 0024 alerts; 0025 early access. ClickHouse: 0004 error tracking; 0005 logs; 0006 AI.
Files have the number and a name; add ClickHouse ones to `crates/core/src/schema.rs`.

## Where things go
- Server: endpoints as `/api/projects/{team_id}/...` like PostHog's, in the crate of the feature.
  New products get a crate: `crates/<name>` with `routes()`, `jobs()`, `run()`, added in
  `crates/api/src/lib.rs` and `server.rs`.
- Web: `web/src/features/<name>/`, see `web/README.md`. Charts are in `web/src/charts`.
- PostHog for comparison, read only: `C:\Users\user\rewrite\ref\posthog`. Copy behaviour and
  stored formats, not code. `docs/compat` has notes.

## Building
Use VMs for builds and tests; there is one for every job, 8 cores each:
`wsl -d rewrite -e dev boat-run <lane> '<path>' -- <cmd>`. It starts a VM if none is free (about
a minute) and somebody else deletes idle ones, so never wait for a slot and never --start or
--stop. Send all checks that belong together as one job, since a new VM builds from zero. The VM
gets the files that Git knows or does not ignore, nothing from C:, and gives back only its output.
The PC has 4 slots (`dev run`): only for what needs files here, the reference PostHog, or images.
At most two jobs at once per agent. Synthetic data only.
Scripts of yours belong in your worktree or your own scratchpad, never in the shared `$TEMP`,
where agents overwrite each other's files.
