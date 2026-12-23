# Testing the whole product

These suites use the built binary from outside, like users do. Every suite starts Postgres, ClickHouse and the app in
containers on a small disk of their own, and removes them at the end. The containers are those of `deploy/compose.yml`,
read from the file at each start: images, settings, users and limits of ClickHouse, memory, rights, networks, health checks.
Other than there, the app is the binary of this lane, and nothing starts again by itself after a crash. Unit tests are in the crates (`cargo nextest run`).

    wsl -d rewrite -e dev run <lane>:<port> . -- bash tools/test/run <suite> [options]

The command builds what it needs and exits with 0 if all is well. It works in Git Bash and in PowerShell.

| Suite | Checks | When | Time | Needs |
|---|---|---|---|---|
| `sdk` | posthog-js 1.467.3 and 1.150.0 (npm and script tag), posthog-node 6 and 4, posthog-python 8 and 3 | Before merging capture, ingestion, persons, flags or replay | 0.5 min | 1 slot |
| `sdk-ai` | The AI wrappers of @posthog/ai and posthog-python (OpenAI, Anthropic, LangChain, Vercel AI), and OpenTelemetry of both, against a stand-in for the models | Before merging capture, costs or `crates/ai` | 0.5 min | 1 slot |
| `load quick` | 45 s at 200 to 500 events a second | Before each merge | 1 min | 1 slot |
| `crash --quick` | Each kind of disturbance once, databases away for 8 s | Before each merge | 6 min | 1 slot |
| `e2e --quick` | Browser tests without those marked `@slow` | Before each merge | 0.5 min and more | 1 slot |
| `survey-move` | The real posthog-js in browsers that were asked at a stand-in for PostHog: after `migrate copy` nobody is asked twice, and whoever was not asked is | After changes to surveys, flags or the copy of persons | 3 min | 1 slot |
| `crash` | Disturbances in random order, databases away for up to 2 min | Every night, and after changes to the disk log or the writer | 35 min | 1 slot |
| `load bursts`, `load idle`, `load overload` | Budgets of [architecture.md](architecture.md) | Before a release | 16, 12, 5 min | **Alone** |
| `persons` | A million persons and 15 million events: how long people wait on the person pages, and whether the jobs and the outbox keep up, while 500 events a second arrive | After changes to persons, groups or their jobs | 15 min | A VM |
| `load month` | A day of 15 million events a month, in one hour | Before a release | 62 min | **Alone** |
| `soak` | The real image with `deploy/compose.yml` and everything at once, for leaks and backlogs | Before a release, and `--minutes 3` after changes to jobs or destinations | 6 h | 1 slot, `--mem 5` |
| `faults` | That the suites find mistakes, see below | After changes to these tools | 20 min | 1 slot, in parts: `--cases 0,1` |

"Alone" means that no other slot is in use: the stack gets 2 CPUs and 4 GB in total, but other jobs still slow down the
disk and the caches of the processor, and may run on the same two CPUs (the last two of the machine). Use `dev run --mem 8`: the stack may use 4 GB, the generator and checker up to
1 GB, and the disk 20 GB. The quick runs fit in `--mem 3`. A quick load run next to other jobs is good for correctness, not for its times.

| Option | Meaning |
|---|---|
| `--quick` | The short version of `crash` and `e2e` |
| `--seed N` | Repeats a run: same events, same order of disturbances. What the server is doing at the moment of a kill still differs. Every run prints its seed |
| `--minutes N` | Another length for `load` and `crash` |
| `--only NAME` | SDKs whose name contains this (`python`, `browser 1.150`), kinds of disturbance (`power-cut,kill-app`), titles of browser tests, or cases of `faults` |
| `--outage SECONDS` | How long a database is away, hangs, is slow or has no disk space in `crash`: `--only both-away --outage 600` |
| `--image NAME` | `soak` with an image that is there, such as a published version, and not one built from this source |
| `--standin` | Tests the stand-in server and not the product |
| `--faults a,b=1` | The stand-in with faults, see `tests/standin/faults.rs` |

Results are in `/home/dev/lanes/<lane>/results/<suite>/<time>`, which Windows shows as `\\wsl.localhost\rewrite\home\...`:
`report.md`, the same as JSON, logs of the three services, and for `e2e` the traces and `screenshots.html`.
A run that was killed leaves containers and a mounted disk. The next run removes them, and so does `tools/test/run clean`.
Do that before `dev lane-clean`.

## What each suite proves
**Every acknowledged event is visible exactly once.** The generator gives each event a number and a uuid and writes down
what was acknowledged. The checker compares this with the query API. An event without an acknowledgement may be there
or not, but never twice. Some requests are sent again on purpose, as if the answer had been lost.

**Its content is what was sent.** The generator makes each event from its number and uuid, so the checker makes it again
and compares name, id, time, elements chain and every property, for up to 20,000 events of a run. It also compares every
recording, and that each distinct id has a person of its own with a plan that one of its events set.

**Persons and midnight.** For 1 % of the events, two ids get a person each and are then merged with `$identify`. All events
must end up with one person who has the properties of both. The last event of each pair is sent again a second later, and
its corrected time crosses midnight UTC in between: it must still be one event.

**Answers follow the rules that SDKs depend on**: 200, or 503 with `Retry-After`, and nothing else, also when the disk is
full. Every flag value is compared with the documented hash.

**Crash** kills the app, ClickHouse and Postgres alone and together, kills the app while it recovers and while it updates the
schemas, takes away, freezes or slows down each database, fills the disk of each of the three, and cuts the power.
Before the load it cuts off the very first start again and again and compares the schemas with those of a clean start.
`--only clock-jumps` moves the clock of the app by up to 3 days in both directions, with libfaketime. An event
that an SDK sends again after a jump of days is then stored on both days, as in PostHog; the checker allows only that. `kill -9` alone cannot find a missing fsync, because the kernel still writes its
cache. The power cut stops the file system without writing anything that was not fsynced, for all three services. While
only a database is gone, the app must go on accepting events. Each of the three has a disk of its own.

**SDK** compares three views: the calls of the application, what a recording proxy saw, and what queries show. The proxy
also answers 503 for a moment. Each client has a project of its own, so anything unexpected is noticed too.

**Memory growth**: the lowest memory of the app must not rise in each of the last three quarters by more than noise,
12 MB in total. A quick run finds about 2 KB per event, a run of 6 hours at 40 events a second about 50 bytes per event.

**Soak** runs the image with the limits, networks and settings of `deploy/compose.yml`, at 40 events a second for as long
as `--minutes` says. At the same time: flags, recordings, exceptions, somebody who opens insights, an alert that is
checked every minute, a webhook that fails now and then and a chat service that is sometimes busy. Each container is restarted
or killed from time to time, the app only in the first half, so that the growth of its memory and its open files can be
seen in the second. At the end:
- every acknowledged event is visible exactly once, as in `load`, and every acknowledged exception
- the webhook got every event it is for, and the chat service got none twice
- no jobs or deliveries wait, none failed for good, nothing ended by itself or ran out of memory
- no container has used more disk than its budget, which grows with the number of events: `BUDGETS` in `tests/soak/run.ts`

## Results of the loss tests

23 December 2026. The question: is every event that the server acknowledged in ClickHouse, once, whatever breaks? The real
server and databases ran on a PC (WSL, 3 GB for the job) at 300 events a second, with recordings and flags. Every
acknowledged event and recording was looked up by its id. The content was compared for every second event of the clock
jumps, and for every eighth to tenth of the other runs.

| Test | Version | Events found of acknowledged | Recordings | Missing | Twice |
|---|---|---|---|---|---|
| 10 minutes without Postgres | `b74d19ab` | 183,900 of 183,900 | 1,839 of 1,839 | 0 | 0 |
| 10 minutes without ClickHouse | `b74d19ab` | 183,900 of 183,900 | 1,839 of 1,839 | 0 | 0 |
| 10 minutes without both | `b74d19ab` | 183,900 of 183,900 | 1,839 of 1,839 | 0 | 0 |
| Clock of the app up to 3 days off, 3 seeds | `c4476fa7` | 67,500 of 67,500 | 675 of 675 | 0 | 0 |
| Random kills of the three and power cuts, 7 seeds of 8 minutes, 301 disturbances, 53 of them power cuts | `c4476fa7` | 1,008,000 of 1,008,000 | 10,080 of 10,080 | 0 | 0 |
| Every kind of disturbance once: hanging and slow databases, full disks, kills during a change of the schemas, and the above | master of that day | 86,700 of 86,700 | | 0 | 0 |

The last two rows, and the clock jumps, ran with the settings of `deploy/compose.yml`. Two of the seven seeds first broke
off, and compared nothing, because the test mounted a disk again that the machine had not released. They count only as repeated.

**The disk log alone** ran against a simulated disk that loses power, fails and reorders what was not synced: 3,444,000 random
cases in 75 minutes on `b74d19ab`, 0 failures. Shorter runs before had found three ways to lose events, all fixed: an
error of the disk that only one of two threads saw, names of files that only looked stored after a failed start, and a
first repair of that which could hide the whole log.

**Not covered:**
- A real disk with errors, and a real loss of power. Errors of the disk were only simulated for the log. The power cut
  stops the file system (ext4) without writing the rest; it cannot show a disk that reports a sync before it is done.
- Other file systems than ext4, network disks, and files on S3.
- A disk that is lost, or a server with one. Then what was not yet in a backup is gone.
- Longer outages than 10 minutes. The log refuses events with 503 when it is full (`LOG_MAX_BYTES`), and SDKs keep them for
  a limited time.
- Changes made after the versions above. `crash --quick` repeats every kind in 6 minutes.

**Known limits:** an event that an SDK sends again after its clock, or that of the server, jumped by days is stored on both days.
A copy of the data directory that was made by hand from a running server is refused if Postgres knows newer events, but
that is noted only every 10 seconds, so after a crash the last ones may be missing unnoticed.

## Browser tests
Write them in `tests/e2e/specs`, and import `test` from `../fixtures.ts`, which explains itself. Each test gets its own user,
organisation and project, is signed in, and has:
- `data.capture([...])`: sends events and waits until queries show them. `data.shop()`: two weeks of a small shop.
- `data.flags([...])`, `data.sql(...)`, `data.api.query(...)`
- `shot("name")`: pictures at desktop and phone width for review, collected on one page

`setup.spec.ts` runs first, on the server without users. Tests on a fake server, with all states of a page, are in `web/e2e`.

## The stand-in
`tests/standin` is a small server that keeps the promises above, with the real schemas. `faults` switches mistakes on and
checks that the right suite finds each one: it loses one event in 10,000, stores one twice, acknowledges before storing or
before fsync, answers 429, gives one user a wrong flag, leaks memory, or answers queries with nothing.

## What the suites use of the product

| What | Used by |
|---|---|
| Settings of [configuration.md](configuration.md); applies its schemas at start; `/_ready` answers 200 only when they are applied and both databases answer. Starts and accepts events while a database is away | all |
| `POST /api/environments/<id>/query/` with a personal API key and `{"query": {"kind": "HogQLQuery", "query": "..."}, "refresh": "force_blocking"}`, answering `results` as rows. HogQL with `intDiv`, `toInt`, `uniqExact`, `countIf`, `toString`, `LIMIT 50000`, the tables `events` and `groups`, `properties.x`, `person.properties.x`, `person_id` | all |
| `GET /api/projects/<id>/session_recordings/<session>/snapshots`: a line `["<window>", <rrweb event>]` for each; 404 if there are none | load, crash, sdk |
| `/e/`, `/i/v0/e/`, `/batch/`, `/s/`, `/i/v1/analytics/events` | load, crash, sdk |
| `/flags/`, `/decide/`, `/flags/definitions`, `/api/feature_flag/local_evaluation`, `/array/<token>/config`, `/static/*.js` | sdk |
| Rows written with SQL into `teams`, `feature_flags`, `personal_api_keys` and `sessions` take effect within 3 s (`CACHE_SECONDS`). The session cookie is called `session` (`SESSION_COOKIE`) and `sessions.token_hash` is the sha256 of its value | all, e2e |

Paths are in `tools/test/lib/api.ts` and `tests/load/loadcheck.rs`.
