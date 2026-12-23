# How we work now (since 2026-12-23 02:00)

Speed first. No pull requests, no waiting for CI, no review rounds, no planted bugs, no soak runs.

- Work in your worktree on a branch from `origin/master`. When it compiles and the tests of
  your own part pass, run `git pull --rebase origin master` and `git push origin HEAD:master`.
  Push small and often. Nobody approves it.
- Conflicts in `Cargo.lock`, `web/openapi.json`, `web/src/api/schema.d.ts`: take either side, then
  regenerate (`tools/generate-api`) and commit. You may add dependencies and routes yourself.
- Edit files outside your part only if you must, and keep it small.
- Migrations: use the number you were given. In ClickHouse only add columns, indexes and tables:
  `DROP`, `MATERIALIZE`, `UPDATE` and changed types rewrite every part, also with `IF EXISTS`.
  Files in `migrations/released.txt` never change. It is filled at each release.
  A lane whose `events` has an index `ai_trace_id_index` has an old form of 0006: run
  `dev lane-db <lane> reset` once. If its `sessions` has no column `apart` (an old form of
  0013), the next test or start of the server makes that table again by itself.
- Write the tests that show the feature works (success, bad input, no access, other project).
  Run only the tests of your own part. If a test of somebody else fails, say so and go on.
- One heavy job at a time per lane: `wsl -d rewrite -e dev run --mem 3 <lane> <worktree> -- <cmd>`.
- Never touch production, never put real data or secrets into the repo, never read or copy `ee/`.
  Delete only what you made. Never run the dev server.
- Report in a few lines: what works, what does not.

## Start
`git fetch origin && git checkout -b <name> origin/master`. Push finished work to master:
`git pull --rebase origin master && git push origin HEAD:master`. Do not hold it back.
The branch `integrate` is gone. `crates/api/tests/server.rs` runs the whole server.

## Numbers for migrations
Postgres: 0010 copy of app data; 0011 definitions; 0012 insights;
0013 destinations; 0014 error tracking; 0015 surveys; 0016 experiments; 0017 web analytics;
0018 recordings; 0019 accounts; 0020 logs; 0021 AI; 0022 cohorts,
actions; 0023 dashboards; 0024 alerts; 0025 early access;
0026 destinations; 0027 cohort_fingerprints; 0028 cohort_history; 0029 event_retention;
0030 error_spikes; 0031 recording_unknown_parts; 0032 repeated_flag_changes; 0033 person_search;
0034 migration_paused; 0035 destination_pause; 0036 disk_log; 0037 data_deletions; 0038 survey_pages;
0039 erased_distinct_ids; 0040 experiment_history; 0041 logs_sampling_rules (N8); 0042 organization_settings (C1); 0043 migration_return (A3); 0044 error_severity (A2); 0045 moved_things (N10); 0046 error_tags (A2); 0047 logs_uploads (N8); 0048 error_attempts (A2); 0049 dashboard_looks (N4); 0050 variable_choices (G2); 0051 personal_settings (C1); 0052 persons_newest (B1); the next free one is 0053: push the line here before you use it.
ClickHouse: 0004 error tracking; 0005 logs; 0006 AI; 0007 insights speed; 0008 web analytics;
0009 person and group index; 0010 other `$` properties (N1); 0011 exchange rates after 2024 (N7); 0012 copied logs and spans (N8);
0013 sessions (web analytics); 0014 person columns; the next free one is 0015.
Files have the number and a name; add ClickHouse ones to `crates/core/src/schema.rs`.

## Where things go
- Server: endpoints as `/api/projects/{team_id}/...` like PostHog's, in the crate of the feature.
  New products get a crate: `crates/<name>` with `routes()`, `jobs()`, `run()`, added in
  `crates/api/src/lib.rs` and `server.rs`.
- Web: `web/src/features/<name>/`, see `web/README.md`. Charts are in `web/src/charts`.
- PostHog for comparison, read only: `C:\Users\user\rewrite\ref\posthog`. Copy behaviour and
  stored formats, not code. `docs/compat` has notes.

## Building
Two places, both good. Take the one with the shorter queue:
- PC: `wsl -d rewrite -e dev run --mem 3 <lane:port> '<path>' -- <cmd>`, 4 slots
  (`dev slot --status`). First choice for small checks: your build folder is still there.
- Slots go to who waits longest; now that can be 30 minutes and more. A time limit belongs
  inside the job (`dev run ... -- timeout 15m <cmd>`), never around `dev run`: there it counts the
  waiting too, kills the job before it starts, and the place in the queue is lost. Same for the
  limit of the tool you start it with: run it in the background. A new lane needs
  `dev lane-db <lane:port> create` first.
- Servers on one Postgres database but with different data directories refuse each other's log
  (migration 0036). Give each its own LOG_NAME, as the tests of app-api do.
- Before each push: `git pull --rebase origin master`, then `git diff origin/master --stat` shows
  only your files. A hook refuses commits that remove more than 4,000 lines.
- VM (open again since 23 December, 12:15, up to 300 hours in all; synthetic data only): `wsl -d rewrite -e dev boat-run --size small <lane:port> '<path>' -- <cmd>`.
  Sizes: small (2 CPUs, 4 GB), default (4, 8; also without `--size`), large (8, 16; needed for CPUS=8, 12 GB, load tests, 90M events). A CPU costs the same in each, so take the smallest that fits; docs/dev-machine.md
  (`dev boat-run --status`, and `--usage` for what your jobs took). For whole suites, large data and browsers. The hours are limited, so
  no trial runs there: check first that it compiles. Never --start or --stop. The VM gets the
  files that Git knows or does not ignore, nothing from C:, and gives back only its output.
Always use the installed `dev`, not a copy in a worktree. At most two jobs at once per agent.
Synthetic data only. Scripts of yours belong in your worktree or your own scratchpad, never in
the shared `$TEMP`, where agents overwrite each other's files.
