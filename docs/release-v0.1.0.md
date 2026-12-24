# Report on v0.1.0

**v0.1.0 is commit `6515b2ad`, built and tested on 24 December 2026. It is for trial installations only.** The next version is [v0.1.1](release-v0.1.1.md). The requests that the server sends to
others have no result on v0.1.0, and **the move from PostHog is not for this version**.

This page says what the program does, what was tested, and what is not known. It is for somebody who wants to decide whether to use it. All data in the tests was
made up. **OPEN** marks what is still missing.

The results of v0.1.0 are in [Tests on v0.1.0](#tests-on-v010). The other tests ran on earlier commits, mostly `1107cf16`, and each section names its commit. They
do not prove the same for v0.1.0.

## In short

- The features of all three stages of the [plan](../PLAN.md) are built, with the gaps below.
- In the tests on v0.1.0 that stopped programs, cut the power or sent bursts, no acknowledged event was lost or stored twice.
- **Two suites failed on v0.1.0.** One failed most likely for a fault in its own check, with all events there. In the other, changes to persons took longer than the limit under load,
  see [Limits](#known-limits). One of the server tests failed too, for a missing line in the documentation.
- Earlier builds could be ended by a stranger with one small upload. On v0.1.0 about 40 kinds of such uploads were tried and none ended the app. It
  also recovered servers that an earlier build had left stuck.
- Install, backup, restore and update passed on x86. **On a real ARM server only install and start were tried**, not restore, update or load.
- It stays within its budget of memory and CPU, measured in full on `1107cf16`.
- With 90 million events and 2 CPUs for the database, a dashboard can take minutes, and single large questions can fail.

## What works

Found by reading code and tests at `7fc77b15`; [completeness.md](completeness.md) has the proof and the gaps of each line.

| Stage | Works | Largest gaps |
|---|---|---|
| v1 | Capture with PostHog's SDKs, persons, groups, trends, funnels, retention, paths, dashboards, cohorts, feature flags, SQL editor, session replay, several organisations and projects | No transformations, heatmaps, SSO or roles. Recordings lose their style if the stylesheet is on another server |
| v2 | Web analytics, error tracking with source maps, experiments, surveys, destinations, alerts, reports by mail | Fewer destinations, batch exports only to S3 |
| v3 | Logs and traces, observability of AI calls, MCP server | No evaluations of AI calls, no assistant in the app |
| Operation | Install with one command, updates with migrations, backup, restore, move from PostHog and back | v0.1.0 is for trials, and the move waits for v0.1.1 |

## Tests on v0.1.0

One round on `6515b2ad`, in the night to 24 December, on rented x86 machines that lost 10 to 30 % of their CPU time to others. So times are not comparable with
those of earlier builds. "As reported" means that the log was not seen for this page.

| Suite | Result |
|---|---|
| Server tests | **1,828 ran: 1,825 passed at first, 2 more when repeated alone, 1 failed.** The two ran out of time at first and then took 123 and 201 s (`the_recovery_crashes_too`, `a_way_back_on_which_everything_is_killed`). `skipped_tests_are_in_the_table` **failed**: a line was missing in the documentation. It is there since `41a3478a`, and the test was not run again. Of 39 tests that the normal run leaves out, 11 ran and passed |
| Format, lints, API description, tests in the documentation | Passed |
| Browser tests | 106 of 106 passed. The 107 in earlier results counted one step twice |
| Real SDKs, also for AI, and the move of surveys | Passed |
| Kills, power cuts, full and dying disks, databases away: 32 disturbances | **The suite says FAILED**, most likely for a fault in its own check: it counted seconds after the end of the load as seconds in which too few events were accepted. All data was there: 498,300 of 498,300 events, none doubled, all visible after 21 s, and the 250 recordings that were played were whole. The check is corrected since (`4563f3cc`), and was not run again |
| Bursts | Passed, 64,800 of 64,800 events, none doubled, at most 259 MB for the whole stack |
| Overload for 3 minutes | Passed, 2,343,063 of 2,343,063 events, none doubled. All visible after 463 s. 1.1 % of the requests for flags got a 503. It ran after the other suites |
| The move runbook, all commands | Passed, with a few made-up events beside a stand-in for PostHog |
| Idle | Passed, 156 MB for the whole stack, 14 MB of it the app |
| Changes of persons under load, with 1 million persons and 1 million events | **Failed.** Three changes took 2.3, 3.1 and 7.2 s, where 2 s is the limit, see [Limits](#known-limits). Two of its checks also had a fault, corrected since and not run again. No event was refused. Of 99,600 events 68 were not there at the end. By their ids all belong to persons that were deleted after these events were sent, so none counts as lost |
| Three checks that the test tools find planted faults | As wanted. The other cases did not run |
| Attacks: rights of others, organisations, limited access | 0 problems. For 14 routes the test cannot prove that they refuse others |
| Attacks: 44,943 requests with bad input to single routes | One failed at first, a large join in SQL: the test gave up after 60 s, at the same moment as the server. Repeated with more patience, the server said after 60 s that the query took too long, and went on working |
| Attacks: many requests at once | 17,290 requests. At most 293 MB of 768, others waited at most 0.65 s, 12,200 of 12,200 events there, none doubled |
| Attacks: up to 800 requests of strangers at once | 0 problems, at most 175 MB. A member meanwhile waited at most 1.3 s |
| Attacks: small uploads that grow in memory | Passed, [see below](#small-uploads-that-grow-in-memory) |
| Attacks: very small values on every route | **Not finished.** 86 of 98 measurements, all answered, at most 163 MB. 12 kinds of empty logs and spans were not measured |
| A server that the candidate `7b5c74ca` left stuck gets v0.1.0, with 768 MB | Passed, on the second try: at the first the test itself had an error. After an upload of events all was stored within 34 s, after one of logs within 8 s. The app was never killed again. All 1,630 events and 1,040 logs were there, none doubled. The change of 8 persons that was too large was left out, with a warning for each |
| Install, sign-up, backup during load, both ways of restore, a new server from the backup | Passed, 6 of 6 |
| Update from `1107cf16` under load, and back | Passed, 8 s each way, with 624 and 1,194 events, none lost or doubled |
| [Try a backup and a restore](first-look.md), every command as written | Passed on x86, when repeated: two tries before stopped for faults of the test script |
| The images start, answer and pass their self-test | As reported: passed. The ARM one was only started under emulation, without countries and cities |

**On a real ARM server** v0.1.0 was installed through Dokploy on 24 December, as an empty trial. As reported, all three containers were healthy and took about 315 MB
together right after the start.

**Without a result on v0.1.0:**

| Test | Last result |
|---|---|
| Requests that the server sends to others | **No result on the final build**: stopped to free the machine. Passed on `7b5c74ca` and on v0.1.1 |
| Attacks with flags of large patterns, rules with many patterns, and large answers | Not run. Passed on `7b5c74ca` and on v0.1.1 |
| Slow connections, proxies, and SDKs that catch up during an attack | No run is known. On `1107cf16` the proxies passed. Slow connections **failed in 2 cases** with 4 CPUs. The SDKs passed with 8 CPUs and **failed twice with 4** |
| The load of a month, and the budget with 15 million events | Not run. Passed on `1107cf16` |
| Power cuts and dying disks in the moment a recording is stored | Not run. Passed on `1107cf16`, and that code is the same |
| Long tests of the log on disk, of recordings, and of deletion in S3 | Not run. Passed on `1107cf16`. That code is the same, but for one function that the deletion shares with others. By reading, it does the same there |
| The other long tests that the normal run leaves out: mostly measurements of speed, and comparisons with a real PostHog | No run is known. 21 of 22 passed on `1107cf16` |
| 12 of 98 measurements with very small values | Cut off by the time limit, see above |
| 6 hours without a break | Not run. [Cut short](#the-6-hour-run) on `96e1db1b` |
| The move beside a real PostHog | Not run. Passed on `1107cf16`, and the code of the move changed after that |
| Dokploy, full disks, data that does not fit together | Not run. Passed on `1107cf16` |
| Three ways for a [stuck app](operations.md#the-app-restarts-again-and-again-killed-for-lack-of-memory): `APP_MEMORY=3g` with `./analytics install`, the same in Dokploy, and blocking the addresses at the proxy | Never tried. The four blocks of commands there were, and worked |
| Restore on ARM | **Not proven.** Passed only on `83b45b01`, under emulation |

### The files

| File | Size | SHA-256 |
|---|---|---|
| `analytics-amd64.tar.gz` | 109,767,768 bytes | `82a0a3ccb1d7172d1fe411d71e68c4d054fbb9d8325158791a2b9ce69cd02d01` |
| `analytics-arm64.tar.gz` | 107,561,530 bytes | `b3e4238dbbcf0d76e0966a2155dea4552740fc648e8ad7ae5ef60da37e85ed52` |

The source is the branch `release-v0.1.0`. There is no tag.

## Tests on the earlier 1107cf16

| Suite | Result on `1107cf16` |
|---|---|
| Server tests | **1,744 of 1,750 passed at first, the other 6 when repeated.** 43 more are left out of the normal run. 22 of these ran on their own: 21 passed, **1 fails**. See below |
| Format, lints, tests in the documentation | Passed |
| Web app: types, lint, unit tests, build | Passed: 764 of 764 unit tests |
| Comparison with recorded answers of a real PostHog, 8 recordings | 0 differences, apart from those that were looked at and accepted |
| Real SDKs | 8 of 8 passed, and 4 of 4 for AI |
| Browser tests on the real program | 107 of 107 passed |
| Kills, power cuts, full, dying and slow disks, databases away: 29 disturbances in 28 minutes | 498,300 of 498,300 events, none doubled. All visible 101 s after the end |
| The same in four shorter parts, without dying disks | 499,200 of 499,200, none doubled. All visible after 24 to 205 s |
| 24 power cuts in 5 minutes | 90,000 of 90,000, none doubled. All visible after 14 s |
| The disks die and then everything is killed, 26 times in 5 minutes | 90,000 of 90,000, none doubled. All visible after 27 s |
| ClickHouse away for 45 s, ten times | 162,000 of 162,000, none doubled |
| Bursts | 64,800 of 64,800, none doubled |
| Overload for 3 minutes, more than 2 CPUs can take | 2,809,378 of 2,809,378, none doubled. All visible after 481 s. Slowest event request 2.1 s. 0.4 % of the requests for flags got a 503 |
| Budget | Passed, see [Memory and CPU](#memory-and-cpu) |
| Attacks | **Parts of it failed with 4 CPUs**, see below |
| The load of 15 million events a month, for 40 minutes on an empty stack | Passed: 18,833 of 18,833, none doubled. At most 267 MB for the whole stack, and no growth of the app's memory |
| Idle for 10 minutes, empty stack | Passed: at most 161 MB for the whole stack, 3.7 % of one CPU, no growth of the app's memory |
| A move of surveys, shown by the real posthog-js before and after | Passed |
| Changes of persons under load, with 1 million persons and 15 million events | **Failed twice.** First, the events of about 2,000 deleted persons were not erased within 10 minutes. The second run waited longer and they were gone after 10 minutes, but the people of a group once took 2.07 s, where 2 s is the limit. All 354,100 events sent after the last deletion were stored. A smaller run with 20,000 persons passed. See [Limits](#known-limits) |
| The test tools find planted faults, with a stand-in for the server | As wanted in all 18 cases, over several runs and in part with earlier versions of the tools |
| 6 hours without a break | Cut short from outside after 5 h 53 min, on the older `96e1db1b`. Nothing missing or doubled until then, see [below](#the-6-hour-run) |
| The images for x86 and ARM start, answer and pass their self-test | Passed, ARM under emulation. Countries and cities: passed on x86, not run on ARM |
| Install, backup, restore, update, full disks and Dokploy | Passed on x86, not run on ARM, [see below](#install-backup-and-update) |
| The whole [move runbook](move-runbook.md) beside a real PostHog, with made-up data | Passed, also the way back, a second copy and the closing. 16 of 16 kinds of exceptions stayed in their moved issue, one of them with a source map. 104 of 104 answers of web analytics were the same before and after. A first try was repeated for a fault in the test's own script |

### The 7 failed server tests

All were repeated on the same code. The first five had failed on one virtual machine that was very slow; why it was slow is not known.

| Test | At first | Repeated |
|---|---|---|
| `accounts endpoints::keys_at_every_endpoint` | Ended after 3 minutes without a result | Passed twice |
| `server a_disk_that_fails_stops_the_intake_until_it_works` | Ended after 3 minutes without a result | Passed twice |
| `whole_move rough::a_lost_event_is_found_whatever_the_clocks_say` | Ended after 8 minutes without a result | Passed twice |
| `insights stored::stored_insights_survive` | Only 9,587 of 16,101 events were there when it stopped waiting | Passed twice |
| `routes bad_input::bad_input_is_no_server_error_2` | 4 server errors | Passed twice |
| `app-errors long_names_for_many_frames` | An exception was stored without its issue, 2 of 2 times on one machine | Passed 13 of 13 times on another. **The cause is not found** |
| `app-query forty_large_results_at_once` | 160 MB of memory, the limit is 150 | **Still fails**, 9 of 10 times, with 143 to 179 MB. The earlier `8fe9c7d0` takes as much. After that the limit was raised to 220 (`586f6f77`), and the program stayed as it is |

### Attacks

| Part | Result |
|---|---|
| Reading or changing data of others | 1,223 requests with the rights of another, 32 against the rules of an organisation, 3,212 with limited access: no problem. For 14 routes the test cannot prove that they refuse others |
| Bad input to 442 routes | 44,943 requests, passed. At most 105 MB for one |
| The same request 50 times at once, bodies that grow when unpacked, scripts | Passed |
| 5 minutes of requests from many | Passed: at most 273 MB of 768, others waited at most 0.66 s, no event lost. A short run failed with 25,000 unknown events. By reading the test, it had mixed in the events of the part before it. That is changed, and has not run since |
| Behind Traefik, Caddy and the [gate](operations.md#events-during-an-update-or-a-restart) | 0 of 7,741 requests of others failed |
| Slow connections | **Failed** in 2 of the cases with 4 CPUs, see [Limits](#known-limits) |
| SDKs of servers that catch up during an attack | **Failed** with 4 CPUs, twice. Passed with 8. See [Limits](#known-limits) |

### Security review

Done on 22 and 23 December by agents that also built parts of the program, not by somebody from outside. Nearly all findings came
from reading code. **It was never done as a whole on `1107cf16`:** they read the code of that time, not every line, and later
single changes. On `1107cf16` only the attack suite ran.

#### Small uploads that grow in memory

**The review described here did not find these.** They came up only on the evening of 23 December, after the candidate was built. In all of them a stranger with the
public token sends little, and the server needs many times as much memory to work on it. The app has 768 MB. As the events are already on its disk, the
work starts again after a restart.

**It was shown on the running app**, with the candidate: one upload of 10 KB ended the app 3 times in 45 seconds, and in another run 6 times in 90. Until the
tests stopped, events of others were accepted and not stored. Then 38 different uploads were tried: **5 ended the app 3 times each, and 5 more
reached its limit of 768 MB** without being seen to end it. With 2 GB of memory the app got past it in 3 seconds. What an operator can do:
[operations.md](operations.md#the-app-restarts-again-and-again-killed-for-lack-of-memory).

**In v0.1.0 no upload of these kinds ended the app any more.** About 40 kinds were tried on the real container with its limit of 768 MB. The highest memory was 311 MB, for exceptions,
and events of others were stored within 5 s. The one exception is a delay, see the last row.

The table has the numbers from the work on it. "Before" and "after" are the highest memory in tests of single parts, done by those who wrote the
fixes. For AI events and properties of persons the log was looked at for this page, the other numbers are as reported. "Read" means that nothing was measured there.

| Where | Before | After | State in v0.1.0 |
|---|---|---|---|
| Suggested values of logs and spans | Ended the running app | Read | Fixed (`debc1b5f`) |
| Logs | 918 MB and 173 MB, in two ways | 28 MB, and refused | Fixed |
| Spans and their events | Only calculated | Read | Fixed |
| Properties of persons and groups | 869 MB. This one ended the running app | 127 MB | Fixed |
| Names of new properties | 438 MB for one batch | Read | Fixed: at most 50,000 new names at a time |
| Large AI events | 3,379 MB | 145 MB | Fixed |
| Many different names in one AI event | 724 MB | 118 to 248 MB | Fixed |
| Exceptions | 493 MB | 52 MB | Fixed |
| Destinations, only if one is switched on | 814 MB to find the events, 375 MB to send them | 71 MB each | Fixed |
| Feature flags, 64 requests at once | 774 MB, and 679 MB if a flag uses the property | 9 MB, and 99 MB | Fixed. In the second case 57 of the 64 said that the flag failed |
| A project with 6 very large flags | 241 MB | 44 MB | Fixed |
| Requests to the API before it is known who sends them | 698 MB for 100 at once, 2,481 MB for 400 | 184 and 214 MB, at most 282 MB for 800 | Fixed. Requests of a member all worked meanwhile, the slowest took 0.8 s |
| Lists of persons and groups | Not measured | 79 MB | Fixed |
| All other pages that show such data, and what members store: flags, cohorts, dashboards, reports | Read | Read | Limited, with the gaps below |
| AI calls sent as spans | About 350 MB for one very small upload, part of which may have been left from the tests before it | At most 47 MB, on the real container | No longer seen |
| Events with a long name | 359 MB for one upload | At most 74 MB, on the real container | No longer seen |
| Many events that each set a long property on one person | 484 MB for one upload | At most 161 MB for one, two and four uploads at once, on the real container | **Known delay:** events of others were stored after 59, 152 and 270 s. Nothing was lost and the app did not end |

There is also a second line of defence. If the app is started for the third time with the same events, it takes less memory for them and says so in its log (`d56a5a80`). That
this saves a real server is not shown: the servers in the test recovered, but it is not known if this helped.

What a user can notice of the new limits is in [differences.md](differences.md). Mostly: a page says that something is too large to show, or has fewer rows, and a server that is busy
answers 503. The limits are meant to leave room for usual data.

Where the same fault was looked for: all data of strangers that the server stores, the pages that show it, the bodies of requests, what members store, and the move.
Known gaps:

- Only members can cause it: long lists of insights, templates, experiments, surveys, actions, alerts and variables, and dashboards with 300 tiles.
- The clicked elements in one very large AI event can take 100 to 200 MB, by calculation.
- During a move, one AI event of up to 25 MB can need 2.2 GB. The copy then stops, and can go on with more memory. v0.1.1 needs far less.
- **Not looked at:** memory inside libraries, ClickHouse and Postgres, and the web app.
- **Not measured:** slow senders, a move of full size, and how long ordinary large requests get a 503 while there is no room.

#### All other findings

**Three more high findings are open in `1107cf16`**, and fixed after it, so in the candidate and in v0.1.0. All other critical and high ones that the reviewers know of
are fixed in `1107cf16`. "Critical" and "high" are their own ratings:

| Where | Found | Fixed in |
|---|---|---|
| Error tracking | 1 critical: a script from a stranger could end the server. 5 high: exceptions, source maps and names of functions that held up others or filled the memory | `d18b65bd`, `7da046d1`, `2a55ef00`, `62449fd3` |
| AI calls | 2 high: small requests that took gigabytes of memory | `1e73f65c`, `cb5c1362` |
| Logs, traces, flags | 1 high: small packed uploads that could end the app. New in `1107cf16` | `a85cd8fe`, `ba32185e` |
| Slow connections of strangers | 1 high: they used up the memory | `96e1db1b` |
| Persons and destinations | 2 high: memory for many large persons or events | `b7cab482`, `ae809138`, `d80144db` |
| Accounts | 6 high, in three checks: logins, resets of passwords, rights of keys | `e7446655`, `b9cbe1de`, `7e4df05e` |
| Copy from PostHog | 3 high: odd or hostile data of the source | `53869793` |

Fixed after `1107cf16`, so in the candidate and in v0.1.0. **The attacks that show it ran on the candidate, and not again on v0.1.0:**

- High: a stranger with the public token could send survey answers or recordings with very long texts, and the server could run out of memory when a member
  opened the page. Now each request has a limit (`7b5c74ca`). Lists show the first 20,000 characters of an answer, and the export has all of it. An
  export above 64 MB is refused and asks for a shorter time. If the events of a recording are too long for one page, there is an error and not a part. On an older version one request took up to 353 MB; that the app would end is
  calculated, not seen. After the fix, on the candidate, one such recording took the app from 53
  to 157 MB, and four at once to at most 230 MB.
- High if people of other owners have projects on the server, otherwise medium: a member could use up the memory of the server with rules for exceptions,
  logs or traces. The patterns of all rules of a project now share a limit (`eb456773`, `0cd70517`). Rules over it do nothing, and the
  data is stored. The move names such rules. Its author measured 714 MB for stored rules before and 1 MB after. In the attack on the candidate too, stored
  rules took almost none, and the app did not end.
- High if not all members are trusted, otherwise medium: a member who may change exports could end the app with a storage server of their own that sends an
  endless answer. Now at most 64 KB of an answer are read (`2c71dcaa`). Fixed, and shown on the running app: 18 MB in place of 767.
- Medium, found by reading: members of many projects could have the server prepare large patterns of feature flags all at the same time, up to 128 MB for
  each project. Now two are prepared at a time (`bf2ff41a`). A change to flags with such patterns can show later when several wait; until then
  the flags before the change answer. All other flags do not wait.
- Not rated here: three ways in which a member could take much memory or many places at once, with correlations and paths of a funnel (`e224f6d9`), previews
  of actions, survey results and AI traces (`9097389a`), and exports of persons (`09362f73`).

And without a rating known here:

- The gate can no longer be open to the world by mistake, no passwords of PostHog stay behind after the move is closed, and the folder for
  the reports of the move is closed to others (`af70eacc`).
- The counts in a report of the move have no ids in them, and somebody whose rights were narrowed keeps the narrower ones after
  a way back (`57039030`).

Findings of medium severity were fixed too. Among them: recorded pages that could learn the address of the player (`f3541e31`), issues
assigned to people without access (`47983839`), invitations past the rules of the organisation (`b7c2c49b`), and a document
that was built anew for each request (`5119dee2`).

Open:

- What changed late in error tracking, experiments, logs, capture, AI, flags, recordings and surveys was read for who may do what, and most of the
  rest of it. **Not read in full:** parts of experiments, of AI (prompts and the list of tools), of error tracking, and the ends of some files of surveys, flags and recordings.
- **Not read in full by the second reviewer:** the web app, the queries, the calculation of cohorts, the deployment, and parts of the move.
- Medium or lower: the slow connections under [Limits](#known-limits). Not rated: the large join there.
- Low: recordings load pictures from other servers if the viewer turns that on. A stranger can use up the [mails for a new
  password](operations.md#accounts) of an address. An invitation can tell a member who belongs to the organisation. One exception
  with hard names of Rust functions can take 2 s.
- Two libraries for dates and time zones are no longer maintained. No hole in them was known when they were looked at.
- Not proven or not measured: the 14 routes above, and bodies that grow when unpacked for source maps and for one old way
  of packing (lz-string).
- **Requests that the server sends to others** (destinations, alerts, source maps, storage) had a review of their own on `1107cf16`. In 122
  requests to addresses inside, also behind names and redirects, none got through. Alerts and proxy settings were only read,
  and real IPv6 connections were not tried. Nor were real accounts of Slack, Discord, Teams or Amazon S3. Open there, low: names of inside services can be
  guessed from an error, strangers can cause downloads through source maps, and ports on the server's own public address can be reached.
  Low to medium: one very slow storage server can hold up the exports of other projects.

### Install, backup and update

On the x86 image of `1107cf16`, with the scripts of the evening of 23 December. **None of these ran on the ARM image.**

| Test | Result |
|---|---|
| The commands of the install page, behind Caddy, nginx and the gate | Passed, when repeated: the first time the test itself looked for an old heading of the page |
| Install, backup under load, restore, a new server | Passed |
| Update under load from two earlier versions, and back, also after a migration that failed | Passed |
| Parts of the data that do not fit together | Passed |
| Full disks during load, backup and restore, and a disk that breaks | Passed, all accepted events were there |
| A real Dokploy: deployment, restarts, a crash, backup, restore, another version and back | Passed. SDKs lost nothing. The other version was the same program under another name |

Only on earlier versions:

| Test | Last result on 23 December |
|---|---|
| Dokploy with the gate | Passed, on `51783009` |
| What SDKs and closed pages lose during restarts | Measured on `ef7bdcca` and `51783009`, see [Limits](#known-limits) |
| A whole ARM machine under emulation: install, kills, power cut, update, backup, restore | On `83b45b01`. No event lost, but the update command ended with an error and the backup was refused twice. Both were corrected. The backup then passed there, the corrected update did not run there again |

### On earlier versions only

- Databases away for 10 minutes, and clocks up to 3 days off: nothing lost or doubled ([testing.md](testing.md)). No run on
  `1107cf16` is known.
- On `72ad1aa1`, shortly before the final commit, 7 browser tests ran out of time and passed when repeated. One part of the
  crash suite failed three times, as too few events came in one second for its limit. No event was lost, and the limit was
  changed. Another part failed for the wait of 1.67 s, see [Limits](#known-limits).
- On `8fe9c7d0`, the overload test first sent too little to be an overload, and passed with more.

### The 6-hour run

**It was cut short.** Planned were 6 hours. After 5 h 53 min a restart from outside ended it, and it was not started again. So
the test gave no verdict of its own. What it had sent was checked afterwards, by hand, with the same check program.

It ran on a PC with the limits of `deploy/compose.yml`, at 40 events a second.

| | |
|---|---|
| Events acknowledged / found | 847,420 / 847,420, none missing, doubled or unknown |
| Events compared field by field | 19,708, none wrong |
| Recordings found | 8,474, none missing or doubled |
| Planned restarts and kills | 32, all recovered, after 0.5 to 27.8 s. The longest was a restart of ClickHouse |
| Jobs and deliveries more than a minute late | None |
| Memory of the app | The highest value of each half hour was between 118 and 277 MB, file cache included, without steady growth. This was read from the numbers; the test's own check for growth did not run |
| Crashes of the app of its own | None in its log |

Not checked: whether the receivers of webhooks, chat messages and alerts got everything (the app's own records add up), whether
every exception that was acknowledged is there, and the limits for disk space. The PC was very busy at times, which may explain
single slow queries of up to 8.6 s.

It does not say everything about the release. 86 commits lie between `96e1db1b` and `1107cf16`, also in how events are
stored and tried again. It also does not show the log on disk being trimmed, which happens after 48 hours or at 8 GiB.

## The candidate 7b5c74ca

**This is not v0.1.0, and its files must not be installed.** The results here count only for it.
No more tests run on it, so what is not known here stays so.

What differs from `1107cf16`:

- The fixes of the [security review](#security-review) that are named there as fixed after `1107cf16`.
- A chart that is split by a cohort and by all users names the event beside the cohort, as PostHog does (`d87b5f60`).
- The scripts for install and move say more exactly when settings of the move can be deleted (`806a181e`).
- The migrations are frozen. They are the same as in `1107cf16`.

The parts that take in and store events (`crates/capture`, `crates/ingest`), the web app and the way in which the images are built did not change.

What ran on it:

| Suite | Result |
|---|---|
| Kills, power cuts, full disks and databases away | Did not run |
| Bursts | Did not run |
| Browser tests | **106 of 107 passed, 1 failed: the export of persons as a CSV file breaks off**, 5 of 5 times when repeated. This is a fault of the server, new since `1107cf16` (`09362f73`): the end of the file did not work together with the compression of answers. No data is lost. Fixed after the candidate, on `master` (`e0715dfa`): the test then passed 40 of 40 times, with a build for development. |
| Real SDKs | Did not run |
| Server tests | No run is known. On `409ad064`, which lacks only the last fix, 1,061 of 1,061 passed in the parts that ran |
| Attacks | Passed: rights of others (14 routes are not proven, as before), 44,943 requests with bad input to 442 routes, 5 minutes of requests from many (at most 259 MB, others waited at most 0.7 s, 12,200 of 12,200 events), dense bodies, long survey answers, rules with many patterns, and requests to others. The endless answer of a storage server, which had ended the app at 767 MB, now takes 18 MB. **Failed: small uploads that grow in memory**, fixed in v0.1.0, [see above](#small-uploads-that-grow-in-memory). Correlations and flags with large patterns first failed for a fault of the test, and passed when repeated on another machine. Slow connections and proxies did not run |
| The images start, answer and pass their self-test | Passed for both, ARM under emulation. Countries and cities: passed on x86, not run on ARM |
| Install, backup, restore, and the update from `1107cf16` and back, under load, on x86 | Passed, no event lost or stored twice |
| The same on a whole emulated ARM machine with 4 GB, without Dokploy itself | Passed: install of `1107cf16`, update to the candidate under load, backup, and a new install after everything was lost. No event was lost or stored twice. **Not proven: the restore.** The machine was stopped from outside during it, without a failure until then. On ARM a restore has passed only with the earlier `83b45b01`. The way back to the old version did not run there |
| Install page, data that does not fit together, full disks, Dokploy | Not repeated. [Passed on `1107cf16`](#install-backup-and-update) |

## Memory and CPU

The whole stack, held to 2 CPUs and 4 GB, with 15 million events stored. Highest memory at one time, without page cache:

| | All | App | CPU of all, 100 % is one CPU |
|---|---|---|---|
| Idle | 246 MB | 27 MB | 2.7 % |
| 15 million events a month, and queries | 416 MB | 32 MB | 67 % |
| 500 events a second for 5 minutes, and queries | 588 MB | 67 MB | 77 % |

- The budget was 2 GB for all and 200 MB for the app when idle, and 500 events a second.
- All 150,000 events were stored exactly once. The newest one in a query was 3.1 s old (median), at most 6.1 s.
- 99 % of the answers came within 4.5 ms for flags and 371 ms for events. In an earlier version it was 66 ms for events.
  The cause is not found.
- With only 0.8 CPU, and with the gate, it was only measured in earlier versions. Both passed.

More in [operations.md](operations.md#memory-and-cpu).

## Differences from PostHog

[differences.md](differences.md) has all of them. The ones that most people will notice:

- The pages are our own design. Old links still lead to the right page.
- Sign-in is by address and password. There is no SSO, no passkey and no role.
- A few numbers change, such as those of old experiments and the average session length.
- Slack needs the address of a webhook for each channel.
- Missing as a whole: heatmaps and the toolbar, data warehouse, notebooks, workflows, the assistant in the app.

## Known limits

**Under attack**

- **Servers with 4 or fewer CPUs: SDKs of your servers catch up slowly.** Each had 12,000 events waiting while about 16,000 hostile
  connections were held. With 4 CPUs, posthog-node needed 5 minutes. posthog-python had delivered 10,100 when the test stopped it
  after 10 minutes, so **a loss is not excluded**. With 8 CPUs both needed about half a minute. The attackers ran on the
  same machine and took CPU too. Fewer than 4 CPUs were not measured.
- **2,000 slow connections at once**, with 4 CPUs: during slow logins 1 of 45 pages of others failed. With clients that do not take
  their answer, larger events of others waited up to 13.5 s. The app did not end. What helps: [Large and slow
  requests](operations.md#large-and-slow-requests).
- **A large join in SQL** by somebody who is signed in is stopped after 60 s, with an error. Other queries go on.
- **Many events that each set a long property on one person** hold up the events of all others: for one minute after one such upload, and four and a half after four at once. Nothing is lost. In v0.1.1
  others wait 3 to 9 s. The price is that some events of very large persons show only a part of the person's properties, see [differences.md](differences.md).

**Speed with much data**, with 2 CPUs and 2 GB for ClickHouse and 90 million events in 180 days. The first four rows are from `1107cf16`. The dashboards were
measured twice, all else once. The machines lost CPU time to others, so the times are rough. After that,
questions of insights got 300 s in place of 120 (`46267eaa`), and questions about sessions another setting that was faster in a trial (`cd03b7be`, [numbers](hogql.md#insights-over-90-million-events)). The table does not show either.

| What | Measured |
|---|---|
| One person opens a dashboard of 20 tiles, or five people the same one | None failed. For one person the last tile came after 53 s in one run and **325 s** in the other. Most likely the slower machine had less CPU to give, which is not proven. Then five people had the same one after 13 and 39 s |
| Five people who each open another dashboard of 20 tiles, over up to 90 days | All was there after about **10 minutes**, and **1 of 100 tiles failed in each run**. It was the same one, which takes 10 s alone and here passed its limit of 120 s for lack of CPU. It can be loaded again: the second time none failed. In an earlier version 20 and 49 of 100 failed. New events were stored all the time, the slowest insert took 7.7 s |
| Web analytics | No question failed. The whole page was there after 12 s for 7 days and 34 s for 30 days. More than 30 days was not measured |
| Lists of the newest events, and people by event, in SQL | Newest events within 0.3 s. People by event 6 s. **Counting people exactly over all events took 21 s and 699 of 700 MB: it can fail** |
| Charts of sessions over 180 days, earlier version | Trend by session 55 s. Retention by session 139 s and 696 of 700 MB: **it can fail** |
| Other charts over 180 days, earlier version | The slow ones 11 to 39 s, some paths 63 s. None failed when run alone |

With 30 million events in 60 days, an earlier version showed the whole page of web analytics after 8 s for 7 days and 21 to 23 s for 30 days.

**After an outage** events are safe, but can become visible late: up to 205 s after the end of a crash test, and 8 minutes
after an overload.

**A wait of 1.67 s, not explained.** Once, on `72ad1aa1`, 92 requests with events or recordings took over 1 s while
ClickHouse was away. None was lost. It did not come again in ten outages on `1107cf16`, with at most 0.45 s. The
disk of the test machine is likely, but not proven.

**Updates and restarts** stop the app for about a second. Whether SDKs lose events then depends on the proxy: with the
settings of the [install page](install.md#2-reverse-proxy) they lost none, with others up to 50 events in a test. An event that a browser sends in the moment its page is closed
is sent only once, and can be lost if the app is killed just then. [Numbers](operations.md#events-during-an-update-or-a-restart).

**A session can miss events after a hard kill of ClickHouse.** If ClickHouse is killed in the very moment in which it stores a batch, a session can miss events of
that batch, although the events themselves are there. A daily check repairs this for events of the last three days. For events with an older date the session stays wrong until all sessions are made
again with `docker compose exec app /analytics sessions rebuild`, or until a migration ends. v0.1.1 will have the same limit. Planned for later: the daily check goes by the time at which an
event was stored, and so covers these too.

**An event stored twice, once.** In a flood in an earlier version, an event that was sent again across midnight UTC was stored
on both days. The cause is not confirmed.

**Erasing the events of deleted persons can take long in a large project.** With 1 million persons and 15 million events on 2 CPUs, while 500 events a
second arrived, it took 10 minutes for about 2,000 persons: eight requests for one person each and two for 1,000 each. One person took 15 to 50 seconds,
and 1,000 at once about two and a half minutes. The more days a person has events on, the longer it takes. An earlier version of the same day took 81 s
for all. Of the 33,000 events sent before the last deletion, 42 were not there at the
end. They belong to persons, and the test expects that a deletion takes some of these. It did not check each one.
No complete run of this test with this size has passed, in any version.

How it works, mostly from reading the code:

- Requests are worked off one after the other. The events go first, and then the stored sessions of those days are made again, which takes
  most of the time. So the events of a later request stay until the earlier ones are done.
- A request is never given up. It goes on after a restart, and is tried again after an error.
- Until all is done, web analytics and other questions about sessions read the events. The numbers stay right, but pages load more slowly.
- If a session of an erased person keeps getting new events, this can fail and is tried again later, and other erasing on the server
  waits. It ends when the session goes quiet, or at the end of the day (UTC).

v0.1.0 has a faster version (`ecdc3914`, `7aa2a68f`), which should also no longer wait for a session that is still in use. In its test, the events of about
2,000 persons were gone after 60 s, but with 1 million events in place of 15. **OPEN:** how long it takes with as many as above.

**Changes to persons can be slow while many events come in.** Measured on v0.1.0 with a million persons, a million events and 500
new events a second: setting a property took up to 2.3 s, deleting one person up to 3.1 s, and deleting 1,000 at once up to 7.2 s. The first two were tried 8 times each, with a median
under 0.1 s, the last one twice. They may wait while a batch of new events
reads its persons from the disk, or the machine was slow: others took 30 % of its CPU time. Neither is proven. In this test no event was lost or refused. Reading the code found
no slow part, and v0.1.1 changes nothing here.

**An exception without its issue.** In one server test, 2 of 2 times on one machine, an exception was stored but belonged to no issue.
It passed 13 of 13 times on another machine. The cause is not found.

**ARM:** on a real ARM server only install and start were tried. Restore, update and load were not. [This page](first-look.md) tries a backup and a restore there.

**Holding requests with `TRAEFIK_HOST` needs Traefik 3.8,** the only version it was tried with. By reading, 3.6 does not know one of the settings and then ignores all of them: updates and restarts
lose events, and the switch of the address in step 6b of the [move](move-runbook.md) changes nothing. The app itself stays reachable at its own domain. A new Dokploy can still have an older Traefik, so look:
`docker ps --format '{{.Image}}' | grep traefik`.

**Over IPv6, one sender can use up what Traefik holds for the app.** By reading its source, Traefik counts each IPv6 address for itself, and one machine often has many. Others then get a 503 until it stops.
The same is so behind a Cloudflare Tunnel. Without a tunnel it helps to close IPv6 in the firewall of the provider. Not tried.

**Behind a Cloudflare Tunnel**, which gives Traefik plain HTTP, the setting `TRAEFIK_HOST` has no effect, and the address of every visitor is that of the tunnel. So countries and cities
are wrong, and so is all that counts by address. v0.1.1 has the settings for it. **The settings
`TRAEFIK_HTTP_ENTRYPOINT` and `CLIENT_IP_HEADER`, which the install page on `master` names, do nothing in v0.1.0.**

**Not covered by any test:** a real broken disk or a real power cut, file systems other than ext4, and outages of more than 10
minutes. If ClickHouse's disk dies in the moment of a write, the events of about a second can be missing until they are
[processed again](operations.md#memory-and-cpu).

## Known and open beside that

These were found by reading and were planned for v0.1.1. Most are already changed in v0.1.0. Its server tests passed, but no attack looked at each of them.

| What could happen in the candidate | Who can cause it | In v0.1.0 |
|---|---|---|
| Several pages with very long survey answers, AI traces or recordings, opened at the same time, take much memory | A stranger sends the data, members open the pages | Changed: less at once |
| The list of events beside a recording is not shown if their texts are very long | A stranger, for a recording they send | Changed: shows the start of each text, in smaller pages |
| A malformed AI call breaks off the request that carries it | Whoever sends it | Fixed |
| The export of a survey is slow after very long answers | A stranger sends the answers | Changed: only the pages near them stay small. Not measured |
| An answer to an assistant (MCP) with very many values takes much memory | Members | Fixed: it is refused |
| Low: unusual logs take more memory than is counted for them | Whoever sends them | Fixed |
| Low: a survey with an impossible start date makes the list of surveys of its project fail | Members | Fixed |
| Erasing the events of many persons takes long, see [Limits](#known-limits) | - | Changed, see there |
| Two exports of persons that stand still block those of others for 6 hours | Members | **Open** |
| Several saved flags with large patterns can hold connections to the database for 10 to 20 s each | Members of many projects | **Open**, as far as known |
| The four low points on requests that the server sends to others, see [Security review](#security-review) | Members, and strangers for source maps | **Open** |

## Install, back up, move

v0.1.0 comes as a [file for each architecture](#the-files), with its source in the branch `release-v0.1.0` and without a tag. The first command of the install page fails for it; the lines
below that command there are the right ones. **Only for trials:** do not move your PostHog to it.

| | |
|---|---|
| Install | [install.md](install.md#1-install), [with Dokploy](install.md#dokploy) |
| Update, and back | [operations.md](operations.md#update) |
| Backup | [install.md](install.md#4-backups), [operations.md](operations.md#backups) |
| Restore, also on a new server | [operations.md](operations.md#restore) |
| Move from PostHog | [Step by step](move-runbook.md), [what is moved](migration.md) |
| Way back to PostHog | [move-runbook.md](move-runbook.md#going-back). It ends when the old PostHog is deleted |

The copy takes about 3.3 minutes for each million events, measured up to 6 million.

## Still open

What is still open before a move is in the [report on v0.1.1](release-v0.1.1.md#still-open). Around it:

- [ ] **OPEN** Clean-up of worktrees and branches. Volumes without a label of this project have an unknown owner and must stay
