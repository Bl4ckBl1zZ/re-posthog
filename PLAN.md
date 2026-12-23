# Plan

Owned by the orchestrator. Enough to resume from after an interruption.
Shared rules for agents: [docs/agent-rules.md](docs/agent-rules.md).

## State
Phase 1 is running. Started 2026-12-22. The limit of 8 agents was lifted by the user on
2026-12-22; the machine limits and the boat cap still apply. All run on the PC.

| Task | Status | Lane:ports | Owns |
|---|---|---|---|
| P0.1 Machine setup and dev tools | merged (PR 2) | | |
| P0.2 SDK wire formats and fixtures | merged (PR 6) | | |
| P0.3 Migration inventory | merged (PR 5) | | |
| P0.5a Skeleton and log contract | merged (PR 1) | | |
| P0.5b Schemas, contracts, fakes | merged (PR 3) | main:21500 | |
| A1 On-disk log | PR 21, fixes written; full suite, 60 planted bugs and benchmark started again after the T3 restart | a | crates/capture/src/disk_log |
| C1 Accounts | PR 8, all 13 fixed (1ce7205), master merged, second security re-check running (rev31) | c | crates/api/src/accounts |
| C2 Jobs | merged (PR 23) | jobs:22000 | crates/jobs |
| E1 HogQL | fixing review findings (2 critical); then ClickHouse migration 0003 (own columns) | e | crates/query except insights |
| F1 Web shell | PR 17 (a68bf0b) green, re-check running (rev32); PR 29 on top (building blocks, account flows; 3df05d3) green, review running (rev33). After PR 8: move sign-in and settings to the generated client | f | web except charts |
| F2 Charts | merged (PR 7) | charts:22100 | web/src/charts |
| G1 Migration base and check | PR 11, fixing re-check findings (6 before copy); migration 0009 | g | crates/migrate except convert |
| G2 Format converters | merged (PR 14) | convert:22200 | crates/migrate/src/convert |
| H1 Reference PostHog, differential tests | PR 28, fixing 6 high review findings (could say "0 differences" without comparing); then part B: traffic for every insight type, small PRs per area; the filled migration source is in `/home/dev/reference` (stopped) | h | tests/reference, tests/differential, tools/test/reference |
| H2 SDK, load, crash and browser tests | PR 25, review running | sdke2e:22300 | tests/{sdk,load,crash,e2e}, tools/test |
| P1 Images, install, backup | PR 12, fixed (1892bcb), re-check running | pack:22400 | deploy, Dockerfile, docs/install.md, docs/operations.md |
| A2 Capture endpoints | PR 18, fixing re-check findings (2 high: small requests starved, windows charged in full), then short re-check of those | cap:22500 | crates/capture except disk_log |
| A3 Ingestion, writer, GeoIP, mirror | PR 24, fixing review findings (4 high); then `prepare` and `ingested_event` | ingest:22600 | crates/ingest |
| B1 Persons, groups, merges | PR 16, fixing review findings (3 high); migration 0007 | b | crates/persons |
| D1 Flags and remote config | PR 15, last fixes done (aaff8cd); repeating the comparison with PostHog on 3,000 random projects, then merge | d | crates/flags |
| R1 Recording storage and API | PR 27 (migration 0008), re-check running (rev30); then `prepare` | replay:22700 | crates/replay |
| O1, O2 Overflow builds on boat.dev | merged (PR 10, 22); PR 26 (skip VMs with a full disk, delete nothing) merged and installed | - | tools/dev/boat-run |
| G3 Copy of app data | after G1, G2 | | crates/migrate/src/copy |
| Start-up wiring in `main` | orchestrator, once A, B, C, E are merged | | |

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
  'unsafe-inline'; img-src 'self' data: blob: https:; font-src 'self' data:; media-src 'self'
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
- Accounts: change e-mail address, deactivate and delete users, admin reset of a
  lost second factor, passkeys, social sign-in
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
