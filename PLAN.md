# Plan

Owned by the orchestrator. Enough to resume from after an interruption.
Shared rules for agents: [docs/agent-rules.md](docs/agent-rules.md).

## State
Since 2026-12-23 (user: too much process, build faster): no PR per part, no waiting for CI or
reviews, everything straight to master. Rules for agents: [docs/work/RULES.md](docs/work/RULES.md).
Every area of v1, v2 and v3 is on master. All 1,371 server tests pass together at b61a3dd3
(2026-12-23, 07:26). The user wants to hear "ready to replace PostHog" only after all of:

## State at 16:00 on 2026-12-23 (newer than the table below)
The user said yes to using the PC for long tests, and wants the move to start as soon as possible with
everything brought over: nobody may notice more than the new look. Tests run on the smallest VM that fits

Closed since 12:30: loss of events in the disk log (a fault of the test, e01cf089); Postgres out of memory
(loop disks of the test stack); isolation of projects (300 plans, 200 of 200 runs, c1d874b7); hostile
exceptions and waiting source maps (0b964b2c); killed `cutover --finish` and way back (9f3abf1b); memory of
`verify` with large AI events (d5e1ef59); part A of the last comparison with the real PostHog.

| Open before the final commit | Who |
|---|---|
| Slow, large requests: SDK check and attack once more, then push alone | N9 |
| Address switch in a real Dokploy, limits of the route | P1 |
| Doubled logs after a power cut (cause proven), log alerts, rights of two log routes, dry run of the move | N8 |
| Six faults from part A (fingerprints, numbers in logs) | H1 |
| 6M trial, then 60M on the PC | A3 |
| Runbook followed to its end | G1 |
| Settings that the copy lost (crates/migrate/tests/forgotten) | C1, G2, N4, F1 |
| Web analytics under 5 s for 30 days, then the shared 90M run | N5, N1 |
| Planted faults: all 18 must be caught; new test disks | H2 |

Then on one named commit: full server and web run, all browser tests, `crash --quick`, attack suite on the
image, 6-hour soak, 2 CPU budget, part B with the real PostHog; images, frozen migrations, tag, clean-up.
The early check of the user's PostHog (docs/move-early-check.md) waits for P1's arm64 image and the user's yes.
Mirror, copy and cutover each need the user's yes.

| Before the switch-over | Who | State 2026-12-23, 12:30 |
|---|---|---|
| Disk log: random model, 75 min | A1 | 3,444,000 cases, 0 failed (b74d19ab) |
| 21 disturbances on the shipped settings | H2 | passed: 86,700 events, 867 recordings, none missing or doubled |
| 10-minute outages: Postgres, ClickHouse, both | A1 | passed: 3 x 183,900 events, 0 missing, 0 doubled |
| Clock jumps, random kills with more seeds | A1 | passed: 67,500 events with clock jumps, 1,008,000 events with 301 kills and power cuts (7 seeds), 0 missing, 0 doubled; `crash --quick` once more on the final commit |
| Broken disk, wrong or missing log, full disk with real images | P1 | passed on b74d19ab; local release build is open |
| Whole move and rollback with the real PostHog | G1, A3, H1 | passed 09:39 with synthetic data: 20 of 20 insights and 800 flag results equal, cutover without an unexpected blocker, rollback command run. Passed again as one clean run at 12:27: copy, mirror, A3's mirror test, history, questions, flags, `cutover --finish` (26 s) and the way back, with clients that are pointed back and come again (107 s); once more on the final commit. |
| Compare with the 4th snapshot (1,800 questions) | H1 | 1 of 1,807 insight questions differs (154 this morning), E1's fix is queued; 1,331 plainly equal, 428 by a rule (60 of them really another answer, 49 of those recounted from raw events), 47 refused by PostHog. Events, persons, groups: 0 of 10,485 differ. SQL questions: next session Since 12:20 no question differs unexplained, put together from two runs; 12:55: one full run on master, 0 differences (1,539 accepted by a rule); SQL: 393 questions, 324 equal, 10 by a rule, 59 refused by PostHog, 0 different; 910 small changes tried against the rules, 2 passed and should. Not covered: recordings, bots, AI events, issues (next window). |
| Browser tests on the stack of deploy/compose.yml | H2 | 55 of 55; experiments to be added |
| Speed at 90 million events, 5 people with 20 tiles | N1, E1, N3, N5 | one command, over an hour; needs a VM or a quiet PC |
| Resources: full length, 15 million events | D1 | script ready ; on the PC 500 events/s for 10 minutes: 435 MB in all, 184 MB idle, 300,000 of 300,000 stored once; 15 million on a VM queued |
| Soak, 6 hours | C2 | 3-minute trial |
| Full server run on master | orchestrator | cc369885: 1,522 of 1,525 passed, clippy clean; two of the three fixed since (d829b0dd, b822a303), the third (`hostile_ids_and_sizes_do_not_stop_the_copy`) with A3; 35 skipped ones with N2 |
| Security review | N9 (all), C1 (second reader), C2 (outgoing) | two high findings fixed (memory of the AI intake); attack suite queued Two more high findings in error tracking (C1, 12:18): fixes written, not on master. |
| Deleting whole projects | B1, C1 | on master; test of the whole way queued Passed: neighbours with similar ids keep everything (b822a303); S3 run open. |
| Logs: copy from PostHog, SQL, alerts | N8 | running |
| Gaps of experiments, surveys, recordings pages | N2, N6, R1 | running |
| docs/differences.md, currency rates to today | N7 | running |
| Release for amd64 and arm64, migrations frozen, final report, clean-up | orchestrator, P1 | last |

gate as a fourth service, since no data loss comes first. Later the same day: back to three services, since a proxy that waits (Traefik in Dokploy, Caddy) loses nothing either in the first measurement; the gate is optional and off, pending the Dokploy trial. GitHub refuses runs (its billing). Production mirror, copy and cutover each need the user's approval.

## Machine facts (measured 2026-12-22)
- WSL distro `rewrite` (Ubuntu 24.04, systemd), disk in `C:\Users\user\rewrite\wsl`
- References in `C:\Users\user\rewrite\ref`: posthog 91bf421c, posthog-js
  ac91809b, posthog-python 4b57eac8. `ee/` excluded by sparse checkout.
- Other distros and all existing boat VMs belong to other work: never touch

## Decisions
1. Repo: the existing private, empty `re-posthog`.
2. Docker Engine inside `rewrite`, not Docker Desktop: Desktop runs its own
   2 GB VM outside WSL. A separate daemon also isolates this job.
3. "Never run the dev server" (user's global rule) applies: UI tests run
   against the built binary.

   the slot tool admits heavy jobs by free Windows RAM instead.

5. TypeScript 5.x: openapi-typescript crashes on 7.
6. Several environments per project, person property mode per project, no
   per-resource access rules in v1. Reasons in docs/architecture.md.

## Open decision
Lane E: whether common event properties get their own ClickHouse columns. Measured on
3M events: a breakdown by a JSON property takes 743 ms and reads 1.94 GB; a plain
trend 22 ms, with `FINAL` 263 ms.

## Follow-ups to build
- Start-up wiring: `Accounts` as auth and teams, connect info for client addresses,
  no logging of paths with invite or reset tokens, `jobs()` and `run()` of all modules
- Start-up, as install, update and backup need it: `analytics health` (can accept
  events; independent of the databases), `GET /_ready` (log open, both databases
  reachable and migrated), accepting events before the databases are up, `analytics
  log reset --to-copy <dir>`, end within 40 s of SIGTERM, tracing of `migrate` on stderr
- Contract change (on A1's branch): `prepare` returns the insert token, `batch_token` goes.
  The log stores with a prepared batch the id it was prepared under, so a restored log
  with a new id finishes that batch with its original token. A3 and R1 adapt after the merge.
- Migration numbers: Postgres 0006 `teams.ingested_event` (C1; set by A3, copied by G3).
  0007 persons (B1): version per team, hashes of deleted ids, `migration_state`.
  0008 recording files (R1), 0009 findings of the migration (G1). ClickHouse 0003 own columns for common properties (E1).
- `app_core::migration::{is_open, open, close}` (B1): open from the first `mirror` or
  `copy` until cutover is finished. Person overrides are not folded meanwhile.
- Migration reports flags stored in version 2 (PostHog pilot): they are not evaluated here.
- fancy-regex, regex-automata and regex-syntax are pinned to PostHog's versions (flags).
- Never run `migrate check` during an upgrade of the old PostHog: a long count holds a read
  lock, and the upgrade would make other queries queue behind it. For the guide.
- Migration copies `is_email_verified`: null counts as confirmed, only `false` as not.
  Otherwise users lose their keys and second factor at the first password reset.
- Allocator: jemalloc in the binary (after nine attacks 149 MiB stay, glibc 523 MiB), with
  `narenas:2,dirty_decay_ms:500,muzzy_decay_ms:0`: peak 421 MiB in a soak, one run each;
  the default was once killed at 768 MB. Repeat the soak on the real server. Server
  start-up: HTTP/1 half-close with hyper-util's `auto::Builder` (`axum::serve` cannot: 8
  of 200 beacons of closing pages were stored, 200 with it), with a permanent test over a
  real socket; a header read timeout.
- Wiring: a panic hook that logs only the location, since panic texts can hold customer data.
- Wiring: the shared Postgres pool needs a time limit for sqlx's ping on release, as the
  jobs worker has. Without it, connections that go silent use up the pool for good. The
  `after_release` hook only makes this rarer: sqlx pings a second time without a limit. The
  jobs worker therefore replaces its pool. For the shared pool: try TCP keepalives and a
  TCP user timeout, with a test that silences the network (untested so far).
- Local checks only regenerate files (`rewrite/tmp/regen.sh`); CI runs the full suite.
- O2 merged (PR 22): up to 3 overflow VMs, 40 hours together; checked with 3 real VMs.
- Recordings: the unused end of a file may be cut off; expiry follows the clock by at most
  6 h per hourly run (28 h to catch up after a week off). Restore guide: if only Postgres is
  lost, cleaning stops until the file `replay-installation` is removed.
- Accounts: a reset of an unconfirmed account that has keys demands an answer, keep or remove
  (nothing goes silently). Instance admins reset only users of organisations they are in.
  Follow-up: `analytics reset-password <address>` on the server, for a user in two
  organisations without mail, whom nobody else could reset.
- Stricter than PostHog: API keys cannot invite, change members or `enforce_2fa`, or make a
  project public; deleting a project needs an organisation admin.
- An oversized event in a v0 request: answer 413 and store the rest. PostHog stops at that
  event and loses the later ones. Clients that then halve the batch send stored events
  again, so removing duplicates by uuid is needed; events without a uuid get stored twice.
- Flags: patterns above the size limit match nothing without an error, as in PostHog.
- Wiring: an endpoint for metrics; jobs and flags already offer theirs as Prometheus text.
- CI starts SeaweedFS (pinned) for the S3 test of the recordings (PR 27).
- PostHog answers by chance for several `$groupidentify` of one group in a batch, and for two
  ids of one person changing it at the same time: accepted differences, ours is fixed.
  A change of only `$current_url`, `$browser` and the like is not stored on the person.
- Endpoints the pickers need, still without a server: `event_definitions/` and `actions/`,
  each with `?search=&limit=`, returning at least `id` and `name`. Lane E or C, phase 2.
- Accounts: a wrong code on a reset should answer with `attr: "code"`, not `token`.
- Rule: bytes of a deleted recording are wiped from shared files within 7 days.
- The ClickHouse client sets `wait_end_of_query=1`, so ClickHouse writes every result to
  its own disk. Give the read client a `buffer_size` (lane E, after its review).
- Wiring from ingestion: `context.geoip = app_ingest::MaxMind::open(..)`; capture refuses
  requests with `X-Mirrored-By` (loops); config for the mirror rate (now 1,000 events/s);
  size on disk from the log. Default GeoIP file: DB-IP City Lite (CC BY 4.0, needs a link).
- The mirror gives up half of its backlog when the log is 80 % full, recordings first. Every
  range it gives up is stored; `migrate verify` and the rollback guide must show them.
- Limits of the ClickHouse read profile: 2 threads, 1 GiB and 300 s per query, spilling at
  402,653,184 bytes, 0 refused. The engine must stay below them.
- Repeat all backup and restore tests with the real server once `main` is wired. Idea for
  later: the app copies its own log (`analytics backup-log`) instead of being paused.
- Cohorts lane: for insights a `cohort` condition with `not_in` counts as negated
  (posthog/models/property/parse.py), see crates/migrate/src/convert/README.md.
- Security headers in the server: `default-src 'self'; script-src 'self'; style-src 'self'
  'unsafe-inline' https:; img-src 'self' data: blob: https:; font-src 'self' data:; media-src 'self'
  data: blob: https:; connect-src 'self'; worker-src 'self' blob:; frame-src 'self' blob:
  about:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'`,
  `X-Content-Type-Options: nosniff`, `Referrer-Policy: same-origin`. The live event stream
  must flush its headers at once and send keepalives.
- serde_json has `float_roundtrip` for the whole workspace (comes with H2's PR).
- Compose file: raise the limit of open files (Docker's 1,024 is too low under overload).
- Retries near midnight UTC: a second copy can get another day and so another event key.
  Test with the real server; the window of recent uuids could leave out the day.
- CI: run the browser tests through `web/e2e/run.sh`.
- `analytics log reset` must be wired in `main` (`DiskLog::open`, `reset_to_copy`).
- `from_legacy_groups` counts for `/flags` only; `/flags/definitions` sends the conditions.
- `TRUSTED_PROXIES` is only a count: add an optional list of proxy addresses
- CI: chart gallery tests, migration container tests, image and install tests
- arm64 tests run on GitHub's own arm64 runners (real hardware)
- Job that deletes ClickHouse data and files of a deleted environment (B or A)
- Function in core to write activity log entries, for all modules
- Accounts: deactivate users, admin reset of a lost second factor, passkeys, social
  sign-in
- Funnel charts compared with a previous period

## Rules learned from reviews
- Person uuids are reused when a distinct id returns, so every deletion is
  bounded by its request time.
- Events that we forward to the old instance carry a marker. Keys can differ
  there (cookieless ids, transformations), so the copy skips marked events.
- Compare mirrored timestamps at millisecond precision.
- Lane B: versions of copied distinct ids continue from the copied value, or later
  merges on our side lose.
- Lane G and copy: insert tokens contain the pass number. Copying a day again with
  the same token is dropped by ClickHouse without an error.
- Lane A and mirror: never forward a missing or null `$ip`. Send `0.0.0.0` with
  `$geoip_disable: true`.

## Release and cutover
- The user relies on logs, traces and AI features (v3). Production cutover waits
  until v3 covers them. v1 and v2 can still be released and run in mirror mode.
- The user asked on 2026-12-22 to hear back once this can fully replace the
  PostHog deployment. That needs v3, so v3 follows v2 without asking again.
- Come back earlier only for a decision that is the user's. Still needing
  explicit approval, each separately: mirror, copy and cutover against
  production, any change to production, passing the boat cap.
- Production is arm64: test on real arm64 before cutover, not only emulation.

## Time-sensitive
PostHog deletes AI prompts and answers after 30 days, logs and traces after 14
(defaults; the real settings are not checked). Older content than that will not
exist when v3 is ready, unless it is archived or retention is raised first.

## Waiting on the user

## Overload log
- 2026-12-22, about 21:10: a job waited 16 minutes for a slot. Memory and CPU were
  fine. Three slots were held by long jobs. They were told to split or stop them,
  and boat.dev overflow was started (O1). No new heavy lanes until this is better.

## boat.dev
`boat create`. Extra starts are off; keep them off.
At 2026-12-22 the account had 1,233 h left until 2027-01-08, and other work had
used about 245 h in the last 24 h. Check the 200 h reserve before every start.
