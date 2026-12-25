# Testing the whole product

These suites use the built binary from outside, like users do. Every suite starts Postgres, ClickHouse and the app in
containers on a small disk of their own, and removes them at the end. The containers are those of `deploy/compose.yml`,
read from the file at each start: images, settings, users and limits of ClickHouse, memory, rights, networks, health checks.
Other than there, the app is the binary of this lane, and nothing starts again by itself after a crash. Unit tests are in the crates (`cargo nextest run`).

    wsl -d rewrite -e dev run <lane>:<port> . -- bash tools/test/run <suite> [options]

The command builds what it needs and exits with 0 if all is well. It works in Git Bash and in PowerShell.

**On a VM of Cubicle**, for all that is heavy ([how it works](dev-machine.md#virtual-machines-on-cubicle)), in Git Bash:

    tools/dev/box-run --size large <lane>:<port> . -- bash tools/test/run <suite> [options]

**The round** before a release builds one commit once, and runs each test of the crates once, each job on a Box of its own:

    tools/round build <commit>                 # all jobs, 6 at a time
    tools/round build <commit> tests3 arm64    # only these, as after a failure

Measured on 25 December 2026 with `54899c16`, each from the start of its machine to the end:

| Job | Box | Cubicle | Cost | boat.dev, same commit |
|---|---|---|---|---|
| `web` | `small` | 48 s | $0.0002 | not run; 56 to 61 s the day before |
| `tests1` | `default` | 16 min | $0.0064 | 19 min, 12 % of its CPU time went to others |
| `arm64` | `large` | 15 min | $0.012 | 27 min, 3 % to others; 14 to 19 min for other commits |

On Cubicle others took 0 % during the two long jobs. The other jobs of a round were not measured there yet.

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
| `budget` | Memory and CPU of the shipped `compose.yml` on 2 CPUs and 4 GB: idle, 15 million events a month, 500 events a second, and that each event is stored once. `--events 15` stores 15 million first, `--cpus 0.8` stands for slow CPUs, `--gate` adds the gate. Numbers in [operations.md](operations.md#memory-and-cpu) | Before a release, and after changes to the settings of the databases | 9 min with `--minutes 2`, 45 with `--events 15 --minutes 5` | A VM |
| `pages` | The pages with the heaviest queries over 30 million events, a million AI events, 10 million logs and 100,000 recordings, with the limits of `deploy/compose.yml`: sessions, last seen, traces of AI, the weekly digest, web analytics, errors, logs and recordings. Time, memory and rows of each. Fails if one takes over 10 s or gets no answer | Before a release, and after changes to these queries | 20 min | A large VM |
| `persons` | A million persons and 15 million events: how long people wait on the person pages, and whether the jobs and the outbox keep up, while 500 events a second arrive. `--only group:` measures only the pages with that in their name. The slowest are those of a group, and their worst case is at the limit of 2 s: its events took 0.45 s (median) and 2.01 s at most, its people 1.47 and 1.95 s (23 December 2026) | After changes to persons, groups or their jobs | 30 min | A VM |
| `load month` | A day of 15 million events a month, in one hour | Before a release | 62 min | **Alone** |
| `soak` | The real image with `deploy/compose.yml` and everything at once, for leaks and backlogs | Before a release, and `--minutes 3` after changes to jobs or destinations | 6 h | 1 slot, `--mem 5` |
| `attack --quick` | The real image with `deploy/compose.yml`, attacked by strangers and by the weakest member; two organisations that try to reach each other | After changes to routes, to what they accept, or to rights | about 2 min after the image | 1 slot, `--mem 5` |
| `attack` | The same with every shape for every route, and 5 min of all at once | Before a release | see its report | 1 slot, `--mem 5` |
| `skipped <part>` | The [skipped tests](#skipped-tests) that nothing else runs | Before a release, and after changes to what they test | 1 to 12 min each, `ingest` longer | A VM |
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
| `--gate` | `crash` sends through the gate, kills mostly the app and also the gate, and checks that nobody is left without an answer while only the app restarts |
| `--outage SECONDS` | How long a database is away, hangs, is slow or has no disk space in `crash`: `--only both-away --outage 600` |
| `--image NAME` | `soak` with an image that is there, such as a published version, and not one built from this source |
| `--standin` | Tests the stand-in server and not the product |
| `--faults a,b=1` | The stand-in with faults, see `tests/standin/faults.rs` |

Results are in `/home/dev/lanes/<lane>/results/<suite>/<time>`, which Windows shows as `\\wsl.localhost\rewrite\home\...`:
`report.md`, the same as JSON, logs of the three services, and for `e2e` the traces and `screenshots.html`.
With `BUILT=<directory>` a suite compiles nothing and takes `analytics`, `loadgen`, `loadcheck` and `standin` from there; `soak` and `attack` take the server with `--image NAME`. `PART=1/4` runs the first of four parts of `e2e`, `crash` or `faults`, which take about the same time; all four together do what a whole run does. Lines that begin with `time:` say what each step took.

A run that was killed leaves containers and a mounted disk. The next run removes them, and so does `tools/test/run clean`.
Do that before `dev lane-clean`.

**Bad input** is a unit test: `cargo nextest run -p app-api --test routes bad_input` sends odd values to every route, in
the address and at each place of the body, and wants no 500. New routes of the API document are in it by themselves.
`ONLY_ROUTE=surveys` takes only those with that in their name. With `--success-output final` it lists the routes that also
refuse the request without odd values: behind their first checks nothing is tested until `full_body` has a better one.

**The web app on the real server** is `e2e`. Three of its files go through everything: `routes.spec.ts` fills a project with one of
everything (`tests/e2e/filled.ts`: events, persons, groups, a recording, exceptions, logs, traces, AI calls, flags, experiments, surveys and the
rest) and opens every route of the app, wide and on a phone. A failed request, an error in the console, a crash or something wider than the
screen fails it, and it prints each page that says it has nothing to show, for somebody to look at. It also fails when a `routes.tsx` has a path that it does not
know: add it there. `flows.spec.ts` has what people do from start to end where no other file has it, and `pages.spec.ts` takes pictures in both themes. The tests in
`web/e2e` show the same pages on a fake server. What differs between the two is a mistake of the fake one (`web/src/features/*/mock.ts`): correct it as well.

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
cache. The power cut stops all programs at once, then the file systems without writing anything that was not fsynced, for all
three services. `disk-dies` does the same while the programs still run: ext4 then sometimes says that a sync has worked
although its data is gone (17 of 335 cuts), and the app must not confirm that. Recordings are stored 30 s after a start,
so cuts at random moments hardly ever hit that. `--only power-cut-recordings` and `--only disk-dies-recordings` wait for
the store of a batch and cut within it, say how many did, and play every recording at the end. While
only a database is gone, the app must go on accepting events. Each of the three has a disk of its own.

**Update** (`node tests/update/run.ts --from OLD --to NEW`, two binaries, on a VM) fills an older version over its API and
starts the new one on the same databases. They were restored once before, as `restore.sh` did it until v0.2.2, since a
database of this kind can fail where another one does not; `--fresh` leaves that out. All answers for SDKs must be the same, pages may only have more fields, and the
schemas must equal those of a clean start. The older binary comes out of the image of its release.

**Counts of sessions** (`node tests/load/counts.ts --from OLD --to NEW [--events 12]`, on a VM, with the programs of the
round) is the update to v0.2.2 on millions of events with 2 GB for ClickHouse: time and memory of migration 0015 and of the
job after it, lists of sessions before, during and after, and events that come in the whole time. `--crash --to NEW` stops the
server at bad moments of both instead, and deletes and merges persons right afterwards. At the end each session is compared
with its events.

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
- each new error, each one that came back and each one that suddenly came 100 times was announced once
- no jobs or deliveries wait, none failed for good, nothing ended by itself or ran out of memory
- no container has used more disk than its budget, which grows with the number of events: `BUDGETS` in `tests/soak/run.ts`

A computer that sleeps, or stands still for more than 15 seconds for another reason, is no fault of the app: the report
says when and how long, the time does not count, and what a pause can cause is listed apart, such as a job that was given
up. What is lost, doubled or wrong is a fault also then. Ctrl+C, or `kill -INT` for the process `tests/soak/run.ts`, ends a run:
the report says **Stopped**, and the exit code is 4. `report.md` is written again and again and says **Not finished** until the
end, which is what stays if the computer is switched off.

23 December 2026, `79d4ad4a`, 27 minutes on a VM with 7 restarts and kills: 64,800 of 64,800 events, 648 recordings, 324
exceptions and 841 webhook calls, none missing or doubled. The app used up to 46 MB of memory without the page cache,
Postgres 85 and ClickHouse 251. Not run yet: 6 hours. The disk log takes 2.35 GB for a million of these events, since it
keeps them for 48 hours.

**Attack** has nine parts, which `--only isolation,routes,crowd,cases,pressure,calm,backend,proxy,flood` picks from. It takes the routes from the OpenAPI document of
the server and the lists in `crates/api/tests/routes.rs`, so new routes are attacked by themselves. A new kind of thing
belongs in `tests/attack/world.ts`; the report names ids that nothing was made for.
- *Isolation*: two organisations with one of each kind of thing. The second asks for everything of the first, with its own
  session and key, below the address of the first and below its own, and names its ids inside of requests and queries. No
  answer may have anything of the first, its rows in Postgres must be the same afterwards, none may be missing in ClickHouse,
  and no deletion of them may wait. Routes that refuse those who may in the same way are listed as not proven, such as
  for a body that does not fit; one that fits goes into `bodies` in `isolation.ts`. Then a member tries
  all that the settings of the organisation do not let members do (`rules.ts`).
  Then every route of a project and an organisation is asked by those with limited access (`access.ts`): outside of a
  private project, without the second factor, removed, and with keys for something else. Members, admins and keys also try
  to get more rights. The report has the number of routes for each, and those that also refused the owner in the same way.
- *Routes*: each route, as nobody, with an invented key, and as a member without rights or with the public token. Bodies are large,
  deep, full of small values, packed bombs, of the wrong type, broken, or good. No answer may be a 5xx, and no request may
  take more than 200 MB. The report lists what takes the most memory for each byte.
- *Crowd*: pages, scripts, settings and documents for anybody, each 50 times in the same moment: at most 200 MB for all.
- *Cases*: one file each in `tests/attack/cases` for what the general shapes do not find, see `case.ts`. `--only cases/NAME` runs one.
  `dense` sends bodies that are small when sent and large once read to every route with a public token.
  `rule-memory` saves rules with many regular expressions, and starts from stored ones that are too many.
  `large-answers` opens the answers of a survey and the events of a recording that have 200 texts of 900 KB from strangers.
  `slow` holds ten kinds of requests open that never end, 16,000 connections in all: at most 65 % of the memory limit.
- *Calm*: how long events take when nobody attacks. Give it an older image to compare.
- *Pressure*: the same while the slow connections come from 10 addresses, then from 750. No event may be lost or doubled.
- *Backend*: posthog-node and posthog-python catch up from one address while the server refuses some of it: nothing is lost.
  It needs 8 CPUs, since the attackers share them with the server: there the SDKs take about 30 s for 12,000 events, with 4 CPUs
  posthog-node takes 5 to 8 minutes and posthog-python over 10.
- *Proxy*: Traefik, as in Dokploy, and Caddy in front. One client gets an answer before its body is read (401, 404, 413, 429), and
  at once another sends events on the connection that the proxy kept: they must be taken.
- *Flood*: all that at once with 200 slow connections, for `--minutes`. The app stays below 90 % of its memory limit and does not
  end or panic, others get answers within 5 s, every acknowledged event is there once, and the log has nothing of what was sent.

These holes were found by hand and are part of it now:
- One request with AI spans copied what they share for each span: 5 KB took 1 GB (`many spans of one resource`).
- Strangers could send 2 MB of small values to any route, 60 MB in memory, before the key was looked at (`many small values`).
- `/flags` read the same without a common limit, also packed (`small values, gzip`).
- A template of a destination could name an event thousands of times (test `an_event_cannot_be_multiplied`).
- `/api/openapi.json` was built anew for each request, 65 MB for 57 bytes (part *Crowd*).
- An answer before the end of the body closed the connection without a word, and behind a proxy the request of somebody else
  failed (part *Proxy*, test `answers_say_whether_the_connection_ends`).
- Bodies and heads that never end had no common limit: 600 requests of 1 MB took all of the 768 MB (`cases/slow`).
- Exports of surveys had formulas behind spaces (test `cells` in `surveys/src/results.rs`).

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
| The same again, with exceptions, AI events, logs and spans (867 of 867 each) | master of that day | 86,700 of 86,700 | 867 of 867 | 0 | 0 |
| Power cut while the disks of all three are full, 3 times, and started without space: Postgres ended each time, ClickHouse twice, until there was space | master of that day | 24,300 of 24,300 | 243 of 243 | 0 | 0 |
| Through the optional gate, 29 disturbances, 6 of them kill the gate too; no request stayed without an answer while only the app was down | master of that day | 103,500 of 103,500 | 1,035 of 1,035 | 0 | 0 |

The clock jumps and all rows below them ran with the settings of `deploy/compose.yml`. Two of the seven seeds first broke
off, and compared nothing, because the test mounted a disk again that the machine had not released. They count only as repeated.
The last three rows ran on virtual servers with 8 cores. In the row with full disks every second event was compared.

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

## Skipped tests

`cargo nextest run` skips tests that are marked `#[ignore]`. This table names all of them: the normal run fails if one
is missing or gone (`tests/skipped.rs`, which calls `tools/test/skipped list`). State of 23 December 2026, on `7da046d1` if nothing else is said.

`tools/test/run skipped <part>` runs those that no other tool runs, without the limit of a few minutes per test in
`.config/nextest.toml`. Best on a VM; `log` and `ingest` take about 12 and 7 minutes, the other parts 1 to 3.

| Tests | Why skipped | What runs them | Last run and result |
|---|---|---|---|
| `app-capture::disk_log child`, `app-capture::disk_log_stress child`, `app-errors reader::tests::reader`, `app-ingest::pipeline child`, `app-replay tests::crashes::child` | Not tests: processes that others start, and most of them kill | The normal run, through those tests | With each full run |
| `app-capture::disk_log a_full_file_system_stops_only_appends` | Needs a disk of 20 MB | `skipped log` | Passed, 34 s |
| `app-capture::disk_log_stress a_long_stress_test` | Takes minutes | `skipped log` | Passed: 10 minutes, 11,848 batches |
| `app-ingest::own_clickhouse clickhouse_is_killed_again_and_again` | A ClickHouse of its own | `skipped ingest` | Passed: killed 8 times, 6,000 of 6,000 events, none twice |
| `app-ingest::teams parked_events_survive_a_restore` | A ClickHouse of its own | `skipped ingest` | Passed, 10 s |
| `app-ingest::pipeline a_crash_at_every_point_changes_nothing` | Takes minutes. The normal run takes every second point | `skipped ingest` | Passed: 121 points, a crash at each |
| `app-ingest::own_clickhouse measure_throughput`, `app-ingest::own_clickhouse measure_parts`, `app-ingest::own_clickhouse measure_fsync`, `app-ingest::own_clickhouse measure_idle` | Measurements | `skipped ingest` | Ran. With 2 CPUs and 2 GB for ClickHouse: 2,800 to 4,800 events/s from a backlog in four runs, also on the same machine; about 100 µs of CPU per event here and 200 to 460 µs in ClickHouse, at most 198 MiB here. The version before the sessions table was as fast on the same machine: 4,952 to 4,812. At 500 events/s 5 % and 29 % of a CPU. Idle: 17 MiB, 0.05 % of a CPU. `measure_throughput` first ended at a limit of 60 s, now 10 min |
| `app-query::memory forty_large_results_at_once` | Measures the memory of its process | `skipped query` | Passed since the limit is 220 MB: 140 to 179 MB in 36 runs, before and after the last changes. The limit was 150, so on `1107cf16` it failed 9 of 10 times. It first failed with 242 MB, because it ran on another allocator than the server |
| `app-query::performance five_million_events` | 5 million events | `skipped query` | Passed: 14 queries of 34 ms to 1.7 s, the limit is 10 s |
| `app-persons tests::measure::measure_batches`, `app-persons tests::measure::measure_reads`, `app-persons tests::measure::measure_small_values` | Measurements | `skipped persons` | Ran. 5,000 events of 5,000 persons: 304 ms in the middle if all are new, at most 2.3 s for one batch. With 300,000 persons, a filter for an e-mail takes 0.8 s, a search 5 ms. Eight changes of 1 MB with only tiny values: at most 0.4 s and 97 MB more memory |
| `app-replay tests::sizes::a_million_blocks`, `app-replay tests::sizes::largest_upload`, `app-replay tests::sizes::levels`, `app-replay tests::sizes::storing_hours`, `app-replay tests::sizes::storing_memory` | Measurements | `skipped replay` | Ran. Lists of 10,000 recordings in at most 82 ms; an hour of recording is stored in 155 ms and 1.9 to 2.6 MB; at most 69 MB of memory for full batches |
| `app-deletion tests::neighbours_with_similar_ids_keep_everything_in_s3` | Needs an S3 store, and empties it | `skipped s3` | Passed |
| `app-api::whole_move surveys::nobody_is_asked_twice` | Needs a browser | `tools/test/run survey-move` | Passed, 54 s |
| `app-query::insight_speed fill`, `app-query::insight_speed measure`, `app-query::insight_speed long`, `app-query::insight_speed load`, `app-query::insight_speed pressure` | 90 million events | `tools/test/insight-speed` | Run by E1, N1 and N5, result to come |
| `app-query::web_speed measure`, `app-query::web_speed web_page` | The same events | `tools/test/insight-speed web` | With 30 million events, on 23 December: no query failed, times in [hogql.md](hogql.md#web-analytics). With 90 million: result to come |
| `app-cohorts::speed fill`, `app-cohorts::speed measure`, `app-cohorts::speed clean_up` | The same events and a million persons | `tools/test/insight-speed cohorts` | Passed on 23 December. 32 cohorts one after the other take 105 s, the slowest 11 s, with at most 147 MB. While people query without a break, the slowest three take 60 to 70 s each. Before calculations stopped to pause after 30 s, the slowest was not done after 200 s |
| `app-migrate::history_speed measure` | Takes an hour | `tools/test/history-speed` | Run by A3 with 60 million events, result to come |
| `app-ai::large_texts a_day_with_large_prompts` | Takes minutes, and measures | By hand: `cargo nextest run -p app-ai --test large_texts --run-ignored only` | Result to come |
| `app-migrate::history many_large_events_on_one_day` | Takes minutes, with 2,000 events most of an hour | By hand: `LARGE_EVENTS=2000 cargo nextest run -p app-migrate --run-ignored only -E 'test(many_large)'` | Result to come |
| `app-migrate::history_speed measure_logs` | Takes half an hour | `LOGS=20000000 tools/test/history-speed` | Passed on 23 December. 20 million logs, interrupted twice, took about 18 minutes without a speed limit. The program needed at most 72 MB, a query at the old server 53 MB. They take 2.2 GB here and 0.7 GB for suggestions, and for some time after the copy twice that. `verify --logs` took 17 s, and a second copy 3 s |
| `app-tests::differential answers_like_posthog` | Compares with stored answers of PostHog, takes minutes | By hand: `tests/differential/README.md` | Run by H1 on 23 December, 12:55, on master with the fourth snapshot, as `PLAN.md` says: 0 differences, 1,539 accepted by a rule. Not covered: recordings, bots, AI events, issues |
| `app-api::whole_move stand_in` | No test: the old instance for `move.sh`, until it is killed | `deploy/test/move.sh` | See the result there |
| `app-api::whole_move real` | Needs a real PostHog. The normal run has it with a stand-in: `dry_run` | `tests/reference/session` | Passed on 23 December at 09:39 and, with the way back, at 12:27, with made-up data: `PLAN.md`, and the marks that `session` leaves for each step |
| `app-api::rehearsal a_real_posthog_is_mirrored_copied_and_compared` | Needs a real PostHog | `tools/test/reference/rehearsal`, `tests/reference/session` | Passed on 23 December at 12:20, by the marks of `session` |

Two clocks: `app-api::whole_move rough::a_lost_event_is_found_whatever_the_clocks_say` runs with each full run on one
clock. With ours 10 minutes ahead of the old server, or behind with `-600`, after `apt-get install faketime`:

```sh
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="env LD_PRELOAD=$(ls /usr/lib/*/faketime/libfaketime.so.1) \
  FAKETIME=+600 FAKETIME_DONT_FAKE_MONOTONIC=1" cargo nextest run -p app-api -E "test(a_lost_event_is_found)"
```

**Browser tests** have no `.only` and no `todo`, and two conditions:

| Test | Skipped | Does it run elsewhere? |
|---|---|---|
| `web/e2e/dashboards.spec.ts`, drag and resize a tile at any time, and take it back | At phone width, where tiles stand below each other | Yes, in both desktop projects |
| `tests/e2e/specs/setup.spec.ts` | If the server has a user already | Yes: `tools/test/run e2e` starts with an empty database |

`e2e --quick` also leaves out the two tests marked `@slow`; the whole `e2e` has them (run by H2, result to come). All of
`web/e2e` ran on 23 December: 452 passed, and 6 failed in two files, which are fixed and passed after that.

**Only the CI workflow runs these, and it starts by hand:** the tests of the comparison itself
(`python3 -I -m unittest discover -s tests/differential`: 58 passed) and the two documentation tests (passed). Nothing runs
`tests/reference/test_session.sh` (passed) and `tests/reference/test_stop.sh` (passed, takes a minute); they test the tools for the real PostHog.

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
before fsync, waits for Postgres before it answers, answers 429, gives one user a wrong flag, leaks memory, or answers
queries with nothing.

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
