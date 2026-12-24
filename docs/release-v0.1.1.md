# Report on v0.1.1

**v0.1.1 is commit `d8dbd528`, of 24 December 2026. Its two images were built from `f542c19f`.** Between the two only `deploy/compose.yml` differs: how Traefik holds requests while the app
is away. Unless a line says otherwise, the tests ran with the file of `f542c19f`.

This page says what is new since v0.1.0, what was tested on it, and what is not known. What the program does, its
differences from PostHog, and older tests are in the [report on v0.1.0](release-v0.1.0.md). All data in the tests was made up. **OPEN** marks what is still missing.

## Is it ready for a move?

**v0.1.1 can be installed beside PostHog, and the [early check](move-early-check.md) and a first copy can be made with it.** Make the first copy only when the owner of the server has said yes.

**It is not yet ready to take over the address.** Before that, these must be done:

- on the server of the move, a restore from a backup,
- there too, a look at the address of the visitor and at the limits, behind the real tunnel,
- and `migrate verify` on the real data, without differences that nobody can explain.

It must also run with the `compose.yml` of `d8dbd528`. With that of `f542c19f`, the switch of the address does nothing if Traefik is older than 3.7.

The pause of 1.3 s in the [crash test](#what-failed) is no condition: no event was lost in either run, SDKs wait 10 s or longer for an answer to events, and it did not come again with the same
disturbances. Its cause is not known, so it stays a [known point](#known-limits).

## In short

- In the tests that stopped programs, cut the power, filled disks or sent too much, no accepted event was lost or stored twice.
- **Three suites did not pass:** the changes of persons were too slow at some moments, the crash run too in one of two runs, and 2 of 1,841 server tests failed. A check of code
  style is red too. A fourth, the holding of requests by Traefik, lost up to 34 of 5,000 and passes since `d8dbd528`. [Details](#what-failed).
- A stranger can no longer hold up the events of others for minutes with many long properties. The price is that [some events of very large persons](#the-price) show less of the person.
- The move was followed from the first command to the last, also with little memory, but **only with about 50 made-up events beside a stand-in for PostHog**. A move of real size was not tried.
- It was installed on a real ARM server and passed its self-test there. **Not proven: restore on ARM, and a real Cloudflare Tunnel.**

## What is new

| Change | Tried |
|---|---|
| Many events that each set a long property on one person no longer hold up the events of others for minutes (`4f3b3421`, `f542c19f`) | Yes, on the real app |
| [Small mode](move-runbook.md#only-with-5-to-9-gb-small-mode) for a move with 5 to 9 GB of memory. Large AI events no longer need 2.2 GB (`54f52ae9`) | With made-up data. The copy never had to pause for memory, so that was not seen |
| Events can be [left out of the move by name](move-runbook.md#only-if-you-want-to-leave-events-out) (`da5408e1`) | With made-up data |
| Domains without HTTPS in Dokploy, and the address of a visitor [behind a Cloudflare Tunnel](install.md#behind-a-cloudflare-tunnel) (`34a9ad0b`) | In a real Dokploy, with nginx in the place of Cloudflare's program. Not with a real tunnel |
| Traefik holds more requests of one address while the app is away, 1,500 in place of 500, and older versions of Traefik work too, from 3.6 on (`d8dbd528`) | Yes, with 3.6.7 and 3.8.0 |

The migrations of the databases are the same as in v0.1.0.

### The price

Large persons, with more than 8 KB of properties, get at most 32 MB for the copies that are stored with their events, in one round of storing. After that, the events of the round show only the smallest
properties of such a person, and what the event itself sets. So filters of destinations, exports, and questions that use the person as it was then can miss properties. **A filter such as "is not" can
let an event through that it should stop.** The persons themselves are complete, and no event is missing. The app counts such events as `ingest_events_shortened_total`. More in
[differences.md](differences.md). That the events show the right part is only covered by the server tests.

## What failed

| Suite | What happened |
|---|---|
| Kills, power cuts, full and dying disks, databases away: 30 disturbances, run twice | **Failed on time in the first run, passed in the second.** While only ClickHouse was away, 15 requests with events or recordings took over 1 s in the first run, the longest 1.3 s. In the second the slowest took 0.45 s. The cause is probably a slow disk of the test machine, which is not proven: in the second run, at another moment, one slow write to the disk held up requests for 0.9 s, as reported. The data was complete in both: 498,300 of 498,300 events, none doubled, no differences, and the 250 recordings that were played were whole. All was visible after 74 and 104 s; why it takes that long is open. The 21 s of v0.1.0 cannot be compared: its server had about 85 s more after the load before the check began. On `1107cf16` it was 101 s |
| Changes of persons under load, with 1 million persons and 1 million events | **Failed on time**, see [Limits](#known-limits). No event was refused. Of 81,900 accepted events 59 are not there. By their ids all belong to persons that were deleted after these events were sent, so none counts as lost |
| Requests that Traefik holds while the app is away, with the `compose.yml` of `f542c19f` | **Failed twice: a real loss.** One address sent 500 requests a second while the app was away for 4 s. After 4 tries each, **1 of 5,000 was lost in one run and 34 in another**, all refused with 503. A run between the two stopped early, since Traefik had another certificate after a restart. That was very likely a fault of the test, which is not proven; it did not come again. **With `d8dbd528` it passes**, see below. v0.1.0 has the old settings |
| Server tests | **1,841 ran, 1,839 passed.** `random::queries`: an empty filter in a saved insight was moved without a note. Reported as harmless, since our queries skip it. `a_day_later_nothing_is_left_of_a_project_and_all_of_the_one_beside_it`: very likely a fault of the test, by reading. A changed form of it passed. With the fixes both pass, on a later commit. The 132 tests of `ingest` ran with a corrected test file (`79f3936d`), since the one of this commit did not compile |
| Check of code style (clippy) | **Red**, for one line in the program for the move. It says nothing about how it works |
| The check of the scripts for install | Could not run at first, since a tool was missing on the machine. Passed when repeated |

The fixes for the empty filter, the style and the test of the deleted project are on `master` (`379336d8`) and passed there. **They are not in v0.1.1.**

## What passed

| Suite | Result |
|---|---|
| Browser tests | 106 of 106 |
| Real SDKs, also for AI, and the move of surveys | Passed |
| Bursts | 64,800 of 64,800 events, none doubled |
| Overload for 3 minutes | 1,829,895 of 1,829,895 events, none doubled. All visible after 353 s. 1.1 % of the requests for flags got a 503. For the speed see [below](#is-it-slower) |
| Idle | 160 MB for the whole stack, 15 MB of it the app |
| 14 of the long server tests that the normal run leaves out | Passed. 7 of them ran on `ac60d098`, where the program differs only in the move |
| Attack: many long properties on one person, 1, 2 and 4 uploads at once | Events of others were stored after **3, 5 and 9 s**. In v0.1.0 it was 59, 152 and 270 s. At most 215 MB of 768 |
| Attack: 40 other small uploads that grow in memory | None ended the app, at most 331 MB |
| Attacks: requests that the server sends to others, flags and rules with many patterns, large answers | Passed. They had no result on v0.1.0 |
| Attack: very small values | The 12 measurements that v0.1.0 lacked passed, at most 99 MB. The other 86 ran only there |
| A server that an earlier build left stuck gets v0.1.1, with 768 MB | Passed: all was stored after 23 s and 8 s, nothing lost or doubled, never killed again. The [four blocks of commands](operations.md#the-app-restarts-again-and-again-killed-for-lack-of-memory) for a stuck app worked |
| Install, sign-up, backup during load, both ways of restore, a new server from the backup | 6 of 6, on x86 |
| Update from v0.1.0 under load, and back | 20 and 28 s on a slow machine, with 888 and 1,824 events, none lost or doubled |
| A real Dokploy with HTTPS: deployment, restarts, a crash, backup, restore, another version and back | 14 of 14, SDKs lost nothing |
| A real Dokploy without HTTPS, as behind a tunnel | 3 of 3. Who goes around the tunnel could not make up an address |
| Requests that Traefik holds while the app is away, with `d8dbd528`, with Traefik 3.6.7 and 3.8.0 | Passed. At 500 requests a second from one address, **0 of 5,000 were lost** with the app away for 1 s, three times for 4 s, and for 8 s. Nothing was sent to the app twice. Without an app, a request is given up after 9 to 11 s. A few addresses with many slow connections do not stop others. Nine with 600 each do slow them, up to 7.8 s with 3.6.7 and 2.7 s with 3.8.0, and Traefik 3.6.7 then used all the 1,024 MB that the test gave it |
| A real Dokploy without HTTPS, with `d8dbd528` and Traefik 3.6.7 | Passed: the address moved to the app and back, also with the app away for 4 s, without a failed request |
| The move runbook, all commands | Passed in the usual way, and in small mode without the early check and the way back. With about 50 made-up events, one of them a large AI event, beside a stand-in for PostHog |
| The images | As reported: both start and pass their self-test, ARM under emulation |
| A new installation on a real ARM server | As reported: healthy after a few seconds, self-test passed, 510 MB for the whole stack right after the start. It has no data yet |

The test machines lost up to 43 % of their CPU time to others, so times are not comparable with those of other builds.

### Is it slower?

In the overload test it took in 22 % fewer events than v0.1.0, on a slower machine. So it was compared with `1107cf16` in turns on one machine. For 1,000 events the app needed 121 and 110 ms of CPU,
and `1107cf16` needed 139 and 161 ms. **So there is no sign that it is slower.** It is no proof that it is faster either, since the machine was calmer in its turns. A few percent more for each event are possible.
Each turn was measured until about 95.5 % of its events were stored, so this comparison says nothing about lost or doubled events.

## Without a result on v0.1.1

| Test | Last result |
|---|---|
| **Restore, update and load on ARM** | Never on a real ARM server. A restore passed under emulation, on `83b45b01` |
| A real Cloudflare Tunnel | Never |
| Dokploy with HTTPS, and a PostHog beside it, with the `compose.yml` of `d8dbd528` | Never. Dokploy with HTTPS passed with that of `f542c19f` |
| The move beside a real PostHog | Passed on `1107cf16`. The program for the move changed after that |
| A long copy, and a copy that pauses for lack of memory in small mode | Never |
| Attacks: rights of others, bad input to all routes, many requests at once, strangers | On v0.1.0: passed. For 14 routes it is not proven that they refuse others |
| Slow connections, and SDKs that catch up during an attack | On `1107cf16`: **failed with 4 CPUs**, the SDKs passed with 8 |
| 6 hours without a break | [Cut short](release-v0.1.0.md#the-6-hour-run), on `96e1db1b` |
| The load of a month | On `1107cf16`: passed |
| Long tests of the log on disk and of recordings, deletion in S3 | On `1107cf16`: passed |
| The checks that the test tools find planted faults | On v0.1.0: 3 of 3 |
| [Try a backup and a restore](first-look.md), word for word | On v0.1.0: passed on x86 |
| Full disks during backup and restore, and Dokploy with the gate | On `1107cf16` and `51783009`: passed |
| An update with a migration that fails | On `1107cf16`: passed. This version has no new migration |
| For a stuck app: `APP_MEMORY=3g` with `./analytics install` and in Dokploy, and blocking addresses at the proxy | Never |

## Known limits

Those of [v0.1.0](release-v0.1.0.md#known-limits) stay, apart from the delay by long properties, which is much shorter now, and the settings for a tunnel. In addition:

**Changes to persons can be slow while many events come in.** In a project with a million persons and 500 events a second, single changes to persons took about 3 s in two of the four kinds
tried, one call of eight each: setting a property and splitting. The others took 7 to 40 ms. Deleting 1,000 at once took 2.8 and 4.0 s. Most likely they wait for a batch of
events that reads its persons from the disk; the logs fit this, but do not prove it. Projects whose persons fit into the memory of Postgres should not see it, which was not measured.

**What Traefik holds has an end.** While the app is away, 4,000 requests can wait, at most 1,500 of one address, for about 10 s. So three addresses can use up all places, and others then get a 503.
Before `d8dbd528` it took eight, but a single busy sender lost events. If the app is away for about 9 s or more, requests can be lost, and if the DNS of the server does not answer, one can wait for minutes: both by calculation. An older Traefik than 3.6 was not tried.

**Over IPv6, one sender can use up what Traefik holds for the app.** By reading its source, Traefik counts each IPv6 address for itself, and one machine often has many. Others then get a 503 until it stops.
The same is so behind a Cloudflare Tunnel. Without a tunnel it helps to close IPv6 in the firewall of the provider. Not tried.

**A pause of 1.3 s, not explained.** While ClickHouse was away, 15 requests with events or recordings took over 1 s, in one of two runs of the crash test. None was lost.

**A session can miss events after a hard kill of ClickHouse,** as in [v0.1.0](release-v0.1.0.md#known-limits).

**An empty filter in a saved insight** is moved as it is, and `check` does not name it.

## The files

| File | Size | SHA-256 |
|---|---|---|
| `analytics-amd64.tar.gz` | 109,847,833 bytes | `9997de9da7fe9e05f2105df7038af6334c74d9e82c1106185dac647f35707144` |
| `analytics-arm64.tar.gz` | 107,637,150 bytes | `411771e6c0672f807f6d336fcc11bb1df3d8a325839820ca8b590e3af3603d49` |

The source is the branch `release-v0.1.1`, at `d3f10e26`, which has the faster restore. There is no tag. Install as in [install.md](install.md) **on `master`**: the page in the branch still has the names of v0.1.0. The images
say `f542c19f` when asked for their commit.

## Still open

- [x] The first real move, on 2026-12-24, on an ARM server with Dokploy behind a real Cloudflare Tunnel. Events, logs, recordings, people and
      settings compared without a difference, except for what was left out on purpose. The address went over with 202 of 202 test requests answered.
      A backup and a restore passed there, and a test event had a public address and a country
- **Restore took hours with thousands of parts,** since ClickHouse looks for each file from the start of the tar: stopped after 33 minutes, with
  4 GB. Unpacked first, all of it takes under two minutes. Fixed in `deploy/restore.sh`, on the branch and on `master`. No image had to change
- [x] The mirror was switched off at 11:32 UTC on 2026-12-24, and PostHog was stopped at 11:42 UTC on the word of the owner. Later that
      day the owner had everything deleted: `migrate close` ran, then containers and volumes went. There is no way back
- **Flows that work in another way than in PostHog:** 560 found by reading, 44 of them better here. [The list](ux/README.md)
- **Not compared: the numbers of insights,** since there was no API key of the old PostHog
- **`{filters(column AS timestamp)}` in SQL insights** gives an error. Written for v0.1.2 on the branch `filters-as`, not compiled or tested yet
- **The MCP server of PostHog** does not work with this product: no OAuth, and no `mcp_tools/execute_sql`
- **After any `migrate copy`, `cutover` asks for `verify` again**, with the same option. Its message, "1 of 446 parts are not done", does not say so
- `migrate check` after the switch asks for disk space for a whole second copy. With the data already here, accept that finding
