# Operations

All commands run in `/opt/analytics/deploy`. `./analytics status` shows the
services, whether the app is ready, and the last backup. Logs:
`docker compose logs -f app`.

## Update

    ./analytics update v0.2.0

This fetches the version, makes a backup, switches the files and the image, and
waits until the app is ready. No event is lost meanwhile, see
[below](#events-during-an-update-or-a-restart). At the end it prints the command to go back. That
restores the backup with the old version, and then processes again what the disk
log received since. Do it within the time the log keeps events.

Some minutes later, look whether anything went wrong without stopping:

    docker compose logs app | grep 'events are stored without their sessions'

Nothing is what you want. Once is a moment in which ClickHouse had no memory. Again and again
means that it cannot write the table of sessions: no event is lost, and the sessions are made later,
but queries about them read all events and are slow. The line has the reason, and "Instance" in the
app says it too. If it names a table of `analytics_new`, the database was restored once with an older
version: restart the app of v0.2.3 or later, which repairs that when it starts (see
[Restored databases](#restored-databases)).

Updating the database should take seconds with 90 million events too: new columns are
only announced, which does not depend on the number of events, and ClickHouse fills them
when it merges. Measured with 4 million events in 384 parts: 0.2 s for the files 0006 and
0007. Until the merge, queries read the old events as slowly as before. The exception is 0010: filters on
`$` properties without a column, such as `$os_version`, are 5 to 6 times slower on events from
before it until these are merged (100,000 events: 1.7 s instead of 0.3 s, and 0.07 s after the
merge). Months that are over are rarely merged again. To do it once, at a quiet time and one
month after another: `OPTIMIZE TABLE events PARTITION 202610 FINAL`. It rewrites the month and
needs as much free disk as the month has. A test checks that
no file rewrites stored events. If one ever has to, the app starts working while the last
rewrite goes on. Dropping an index took 17 ms for each part of the table (`system.parts`).

One change of Postgres takes longer, once: 0033 adds an index for the search of persons and
rewrites that table. That took 30 s for a million persons, in which nothing can be read from
or written to it. Events are accepted meanwhile and processed afterwards. The table needs
its own size again as free space on the disk for that time.

If a webhook, another destination or an export to S3 fails after an update with `The address
is in a private network, which this server does not call`, allow it: set
`ALLOWED_PRIVATE_HOSTS=ntfy.lan, 10.1.0.0/16` in `.env` and run `./analytics install`, or set it
under *Environment* in Dokploy and deploy. See [configuration.md](configuration.md).

### Events during an update or a restart
Two servers cannot share the disk log, so the old app stops before the new one starts. For 0.5
to 1 s nothing listens. Migrations do not make it longer: the port opens before them, and events
are accepted while they run (tried with one of 60 s).

What an SDK does then depends on the answer:

| | Connection refused | 502, 503, 504 | 404 |
|---|---|---|---|
| posthog-js | tries 3 times more | 10 times, for more than an hour | **drops the events** |
| posthog-node | 3 times, then keeps them for the next batch | 3 times, 3 s apart | **drops them** |
| posthog-python | 3 times, within seconds | the same | the same |

So the proxy in front should hold requests until the app is back, and must not answer 404:

| Proxy | What to do |
|---|---|
| Traefik in Dokploy | Set `TRAEFIK_HOST` to the domain, see [install.md](install.md#dokploy). For a domain without HTTPS also `TRAEFIK_HTTP_ENTRYPOINT=web` |
| Caddy | The lines in [install.md](install.md#2-reverse-proxy) |
| nginx, others | They cannot wait. Turn on the gate, below |

Measured with `deploy/test/gap.sh`: 10 events per second from each SDK, and 20 requests per
second that are never tried again. An update or a restart:

| | Requests that failed | Lost by posthog-node | by posthog-python | by posthog-js |
|---|---|---|---|---|
| No proxy | 8-25 refused | 0 | 0-11 | 0 |
| Caddy or nginx that does not wait | 9-26 with 502 | 0-5 | 0-11 | 0 |
| Traefik with only the domain in Dokploy | 40 with 404, 3-18 with 502 | 8-17 | 0-50 | 0 |
| Traefik with `TRAEFIK_HOST` | 0 | 0 | 0 | 0 |
| Caddy with the lines | 1-3 with 502 | 0 | 0 | 0 |
| The gate | 0 | 0 | 0 | 0 |

Nothing was counted twice in any run. The same in a real Dokploy with `TRAEFIK_HOST`: a deployment, restarts, a crash, a
restart of ClickHouse, and a deployment that replaces Postgres: 1 of 1,563 requests failed, in the moment of the crash,
and no SDK lost anything. With the gate: 1 of 1,519, in the same moment.
Of the events that posthog-js sends in the moment a page is left, none of 883 was lost in five restarts, with a browser that
reaches the server over a network of its own. They are sent once and never again, so one that arrives in the moment of a
hard kill can be lost: 4 of 1,524 in a smaller test.

**How long the app may be away:** about 20 s, with `TRAEFIK_HOST` or the lines for Caddy. That lost
nothing. After 40 s, posthog-python had lost 50 events with both, and posthog-node 5 with Caddy; with
the gate nothing was lost. An update takes 1 s. Without a proxy that waits, posthog-python loses
events from 5 s on.

**Traefik.** With only the domain in Dokploy, it sends requests to the address of the old container for up to
2 s after that has stopped. In the network of Dokploy nobody answers there, not even with a refusal, so these requests
hang for 30 s and get a 504. Then Traefik forgets the domain, and answers 404. `TRAEFIK_HOST` gives it another
way, which goes before all domains in Dokploy and asks for the container by its name. If that is away, this fails at once, and
Traefik tries again until the app is back. The way is a label of the Postgres container, because that one stays, but it leads to
port 8000 of the app, and Postgres stays in its own network. It works while Postgres restarts
too. The domain in Dokploy must stay. **It needs Traefik 3.6 or later.** An older one does not know all of
these labels, and then leaves out all of them: the domain in Dokploy works, but nothing is held and `TRAEFIK_HOST` moves no
address. Your other sites notice nothing. Dokploy keeps the Traefik that it was installed with, so look:

    docker inspect -f '{{.Config.Image}}' dokploy-traefik

(v0.1.0 and the first v0.1.1, f542c19f, need 3.7.)

Traefik serves your other sites too, so at most 4,000 requests go this way at a time, 1,500 of them from one
address, so it takes at least three addresses to use them up, where it took eight with the limit of 500. More get a 503, never a 429, since posthog-js drops events after that. **A server of yours that sends 500 requests
a second fills the 1,500 in 3 s.** The rest is refused and has to come again, which SDKs do a few times. Measured with Traefik 3.6.7 and 3.8.0: of 5,000 requests
in 10 s, each tried 4 times as posthog-node does, none was lost with the app away for 1 s, for 4 s (three times) and for 8 s (once). At 8 s that is
close to what one can expect: by calculation, losses begin at about 9 s. With the limit of 500, as in v0.1.0 and the first v0.1.1 (f542c19f), 0, 1 and 34 were
lost in three runs with 4 s. **Over IPv6, each address counts for itself,** and one machine often has very many: it can use up the 4,000 alone.
This was so before too. The firewall of the provider can close IPv6 if you do not need it. A request that waits takes about 0.1 MB
of Traefik's memory, and is given up after about 10 s (measured: 8.9 to 11.1 s). **That holds while the DNS of the server answers:** Traefik asks for the
container by name, and if each of its 29 tries hangs, a request can wait for minutes, until the client gives up. **In an attack
Traefik can need 1 GB or more, so give it no smaller limit:** with 5,400 slow connections of nine addresses, 3.6.7 stood at 1 GB, the limit of the test,
and others waited up to 7.8 s; with 3.8.0 it was 0.8 GB and 2.7 s. Both went on, and were normal afterwards. Large bodies stay with the sender. A request is only tried again
while no connection to the app was made, so nothing arrives twice. Do not add `retry.status` to the labels: Traefik
then takes the memory for the largest body for every request, also a small one.

*Behind Cloudflare or another proxy,* all visitors come from few addresses and share the 1,500. Tell Traefik to trust
that proxy: in Dokploy, under *Traefik File System*, in `traefik.yml`, below `websecure`:

    forwardedHeaders:
      trustedIPs: ["<the ranges of that proxy>"]

and start Traefik again. Then set `TRAEFIK_DEPTH=1` and `TRUSTED_PROXIES=2` in the environment of this service, and
the address of the visitor counts (not tried yet with a real Cloudflare). Without the first step, `TRAEFIK_DEPTH=1` puts all visitors together.

### Behind a Cloudflare Tunnel
Here the proxy is `cloudflared`, a container or a service on this server. Traefik does not trust it, and puts its address in the place
of the visitor's. The lines above would change that for all your sites. `CLIENT_IP_HEADER=CF-Connecting-IP` leaves Traefik
as it is: Cloudflare writes the address of the visitor into this header, and Traefik passes it on. `TRUSTED_PROXIES` stays at `1` and
`TRAEFIK_DEPTH` empty. The 1,500 requests then count for each visitor too.

**Anybody can write this header.** Cloudflare replaces it, but who gets around Cloudflare could be anybody they like: false countries,
and no limit for guesses of passwords from one address (the limit for each account stays). So the app reads it only if the request came to Traefik from a private address, as `cloudflared` has.
A stranger who sends to port 80 of the server has a public one, and that one counts. What this does not stop:
- **Other containers in the network of Dokploy, and machines in your own network.** They have private addresses.
- **Strangers, if Docker hides their address:** over IPv6, when the network of Traefik has none, they all seem to come from the gateway of Docker.
- The 1,500 of one address in Traefik, which does not look who sent the header. The 4,000 for all stay.

So close ports 80 and 443 for the internet, in the firewall of the provider: a tunnel needs no open port. Do not set `CLIENT_IP_HEADER` if
requests also come on another way that you need.

Also for a domain with the orange cloud but without a tunnel it does nothing, since Cloudflare then has public addresses: use `trustedIPs` as above.

**Not tried yet** with a real tunnel. To see that it works, send an event through the address and look at its property `$ip`: it has to be yours.

**This does not limit Traefik itself.** Many large and slow uploads take its memory for any site it
serves, with this stack or without: 2,000 connections with 1 MB each took 780 MB without `TRAEFIK_HOST`, and less with it.

What remains:
- `docker compose down`, and a restart of Docker or of the server.
- The first update after an upgrade of Docker Compose can replace all containers, because the new
  version may compare them in another way. It took 14 s in a test.
- An update from a `compose.yml` in which Postgres has no `init: true` yet makes its container anew, once. Postgres is
  away for some seconds. The app goes on accepting events and keeps them in its log until Postgres is back; pages do not
  work meanwhile. Without that line, a health check that is cut off on a very busy server can make Postgres end all connections.

**The gate** is an optional fourth service, a Caddy with a limit of 384 MB, usually about 20 MB. It
holds requests in front of the app, and an update does not replace it.

    ./analytics install --gate 127.0.0.1:8001     # then let the proxy use this address
    ./analytics install --gate off                # after the proxy uses the app again

Neither restarts the app, and both addresses work at the same time, so nothing is lost if the
proxy is changed in between. `TRUSTED_PROXIES` stays as it is. In Dokploy, choose `deploy/compose.gate.yml` as the compose path and the service `gate` for
the domain, and leave `TRAEFIK_HOST` empty.

What strangers can do to the gate, measured for 20 s with a small server in place of the app, which was also away for 10 s:

| Slow connections | Memory | Others |
|---|---|---|
| 2,000 with 300 KB of headers | 122 MB | served within 1.3 s |
| 600 with bodies of 1 MB | 77 MB | served within 1 s |
| 2,000 with bodies of 60 KB | 183 MB | served within 1.1 s |
| 4,000 without a request | 49 MB | served within 1 s |
| Half of all these at once, and 1,000 that leave large answers | 238 MB | wait up to 20 s, as all 2,000 places are taken |
| 2,000 that ask for 700 KB and do not take it | over 384 MB | **the gate ends**, and Docker starts it again |

While the app is away, a few requests get a 502 after 10 s. A higher limit in `deploy/compose.gate.yml` helps against the
last line.

## When the databases do not work

Events are accepted and kept on disk while Postgres or ClickHouse is away, slow or
full, and are processed when it works again. `/_ready` answers 503 and says what
is wrong, and so does the log:

| Text | What to do |
|---|---|
| `Postgres does not answer yet`, `ClickHouse does not answer yet` | Look at that service. The app tries again by itself |
| `updating the database` | Wait. The log says what is done and how many parts of tables ClickHouse still has to rewrite. A restart in the middle is no problem, it goes on |
| `was updated by a newer version of this program` | Start the newer version again, or restore the backup from before the update |
| `was not made by a release of this program` | `DATABASE_URL` or `CLICKHOUSE_DATABASE` names the wrong database. Use an empty one, or the right one |
| `no events are accepted because of the disk` | The disk failed to store something. The app stops, Docker starts it again, and it checks the log. If the disk still does not work, or this happened 3 times in 10 minutes, the app stays up: the pages work, intake answers 503 so that SDKs send again, nothing is processed, and it tries again every 30 s. Look at the disk (`dmesg`). Metric: `log_refuses_writes` |
| `refuses migration …, see the log` | The log has the error of the database. The app tries again every 15 s |

`./analytics status` shows the message. The container stays healthy, so nothing starts
it again and again. `install`, `update` and `restore` wait 45 seconds for the disk and
then end with an error, never with success. A full disk is not a broken one.

If the disk dies while events are being stored, their sender gets an error, although they may be
there after the restart. SDKs send them again. An event with a `uuid` counts once all the same. One
without, as from posthog-python 3, can count twice then.

How long that lasts depends on `LOG_MAX_BYTES`. Of the default, 20 GiB, events have two fifths,
8 GiB: with 15 million events a month and 2 KB each, that is about 8 days. Recordings have as
much, and logs and traces the last 4 GiB. One kind of data cannot take the room of another.

The log also takes room when everything works: it keeps what was sent for 48 hours after it was
processed, so that a restored backup can catch up. Measured with synthetic events and some
recordings: 2.35 GB for a million events, uncompressed. Yours can be larger or smaller.

| Events | In the log all the time |
|---|---|
| 15 million a month | 2.4 GB |
| 1 million a day | 4.7 GB |

From about 1.8 million events a day, their 8 GiB are too small for 48 hours. Then the log deletes
processed events earlier, and nothing is lost. For the full 48 hours, raise `LOG_MAX_BYTES`.

If the log on disk gets full too, intake answers 503 until there is room. Keep the clock
of the server right (NTP): when it jumps by days, events that SDKs send again just
then are stored twice.

Only the very first start waits for Postgres before it accepts events.

### After a crash of Postgres
If Postgres is killed or the power fails, Docker starts it again, and it first repeats what it had
not written to its tables yet. Until then the pages do not work, `/_ready` says `Postgres does not
answer`, and events wait on disk. The log of Postgres says `redo in progress`, and at the end
`database system is ready to accept connections`. Do not restart it in between: it would begin again.

With the settings of `compose.yml`, a million persons and 2 CPUs, this took 7 to 19 seconds in 8
kills under full write load, on a disk that writes 860 MB/s. It is mostly waiting for the disk: with
six databases on one busy disk the longest was 144 seconds. Normally there is much less to repeat.

Do not keep the data of Docker on an image file that is mounted as a loop device. Linux counts the
memory for writing that file as memory of the container, and then ends Postgres for using too much:
in 6 of 10 tests that wrote a lot. `losetup -l` lists such devices. With `DIO` 1 it did not happen.

## The app restarts again and again, killed for lack of memory

Events are on the disk before the app works on them. If something in there needs more memory than the app may have, the
kernel ends the app, Docker starts it again, and it begins with the same events. New events are still accepted while it
runs, but none are stored, and pages work only now and then.

From the third start with the same events on, the app takes less memory for them and writes `the server was started again and again before these events were stored`
to its log. If that is enough, it goes on by itself. This was not tried on a real server yet.

Run the commands in the folder `deploy`. To see if it is this:

    app=$(docker compose ps -aq app)
    docker inspect -f '{{.RestartCount}} restarts' $app      # goes up
    docker events --since 30m --until "$(date +%s)" --filter event=oom --filter container=$app

The last one shows a line for each time that the memory was not enough. If it shows none, the cause is another one: look at
`docker compose logs app`.

**1. Give it more memory for the moment.** Nothing is lost. If the server has it free, take 3 or 4 GB:

    docker update --memory 3g --memory-swap 3g $app

In a test with one stuck upload, 1 GB and 1.5 GB were not enough. With 2 GB the app got past it in 3 seconds, and used 1.7 GB.
Several in a row can need more. When new events show up again, set it back:

    docker update --memory 768m --memory-swap 768m $app

This lasts until the container is made anew, as by `install` or `update`. The other way is `APP_MEMORY=3g` in `.env` and then
`./analytics install`, or in Dokploy in the *Environment*, and *Deploy*. That way was not tried yet in this state.

**2. The last resort: put the log aside.** **This loses all events, recordings, logs and traces that were accepted and not stored yet**, and
the 48 hours that a restored backup could catch up with. The app then starts with an empty log:

    docker compose stop app
    docker run --rm --user 65532:65532 --volumes-from $app --entrypoint mv \
      "$(docker inspect -f '{{.Image}}' "$(docker compose ps -q postgres)")" /data/log /data/log-stuck
    docker compose start app
    docker compose exec app /analytics log accept
    docker compose restart app

Between the last commands the app says `THE LOG IS MISSING`, see [below](#when-the-log-is-missing-or-another-one). Keep the folder `log-stuck`: what was
lost is only in there. No command brings it back, and it takes room on the disk.

Tried on 2026-12-24 with an app that was stuck by one upload: the four blocks of commands of this section, as they are here.

**If somebody does this on purpose, neither lasts,** since the next upload does it again. Then
- update, if there is a version that fixes it, or
- block the addresses for events at the proxy: `/e`, `/i/`, `/batch`, `/capture`, `/track`, `/engage` and `/s`. The pages and the flags go on. **No events
  arrive meanwhile**, and SDKs keep theirs only for a limited time. If you know where it comes from, block only that.

## When the log is missing or another one

The database knows which event log belongs to it. If the app finds no log in `/data/log`
although there was one, or another one, it does not make a new, empty log, since that would
hide lost events. It stays up, answers SDKs with 503, so they keep their events and try
again, and says in its output and on the page about the instance what is missing. It looks
again every 30 seconds.

| It says `NO EVENTS ARE ACCEPTED:` and | |
|---|---|
| `THE LOG IS MISSING` | No log in `/data/log`, but there was one. With `and /data has blobs, ingest`, only the log is gone; without it, the whole volume is another one |
| `the log in /data/log is another one` | The data volume of another installation |
| `THE LOG IS TOO OLD: at least … records that it had are not in it` | An older copy of the right log |

`install` and `update` then end with an error and show this text.

- Usually the data volume is not mounted, or it is the wrong one. Mount the right one.
- If the log is really gone, or you want to use what is there:
  `docker compose exec app /analytics log accept`. Without a log it makes a new one. Events
  that were in the old log and not processed yet are then lost.

It also refuses a log that lacks records which the database has seen in it: that is an older
copy, for example one that was copied by hand to a new machine while the app still ran. Stop
the app, copy `/data` again and start it there. If only Postgres is from a backup and the log
stayed, the app goes on.

If the data volume is lost, also in Dokploy, for example because it deleted unused
volumes: start the stack, and restore the newest backup, without what came after it, with `./analytics restore <backup>`.

A restore needs nothing of this: a restored log says which log it is a copy of.

## Backups

    ./analytics backup               # while everything runs
    ./analytics backups              # list, also those on S3
    ./analytics verify 20261222T031500Z

A backup has the disk log and `ingest/` (events that wait for a retry), Postgres,
ClickHouse and the recordings in `DATA_DIR`.
The app is paused for a moment, up to a second in tests, while the first three
are fixed at one moment; requests wait. It does not have:

- `.env`. Keep a copy elsewhere. **Without `SECRET_KEY`, second factors and
  encrypted flag payloads cannot be restored.**
- Recordings in S3, if you set `S3_BUCKET`. Use versioning of the bucket.

Settings in `.env`:

| Setting | Default | |
|---|---|---|
| `BACKUP_DIR` | `./backups` | Another disk is better. Run `install` after a change |
| `BACKUP_KEEP` | 7 | Backups to keep here |
| `BACKUP_S3_BUCKET`, `_ENDPOINT`, `_REGION`, `_ACCESS_KEY`, `_SECRET_KEY` | none | Copy each backup to S3 or a compatible service |
| `BACKUP_S3_PREFIX` | `analytics` | Folder in the bucket |
| `BACKUP_S3_KEEP` | as `BACKUP_KEEP` | Backups to keep there |

Each backup holds a full copy of the databases: with ClickHouse at 26 GB, seven of
them need about 180 GB. Recordings are stored once for all backups. Those that users
delete, or that expire, are gone from the backups when the last backup from before is
deleted. The backup stops before it starts if the disk would get too full.

Old backups are deleted only after a new one is complete, and not if they are more
than twice as large as the new one: then data may have been lost, and you decide. A
backup refuses to start if an existing one is not older, since then the clock is
wrong. To move backups elsewhere, move the whole folder, with `recordings`.

Every installation needs its own `BACKUP_DIR` and `BACKUP_S3_PREFIX`; the backups of
another one are refused. A new server counts as another one, also with the old
`.env`, until you restore one of those backups. Then it continues them, so the old
server must not go on.

Each backup also reads a part of the stored recordings again, so that each is read about
once a month, and repairs damaged ones if the app still has them. `verify` and `restore`
read all that the backup needs. If a backup is killed, `/data/.backup-*` in the data volume can stay
until the next one. It shares files with the running log: never open it as a log.

Backups are not encrypted. They hold personal data.

## Restore

    ./analytics restore 20261222T031500Z

It checks all files, loads both databases next to the current ones, stops the app,
switches, and starts it. If something fails before the switch, the current data is
untouched. The disk needs room for a second copy of the databases until it is done.
If the backup is not here, or damaged, it comes from S3.

| Option | |
|---|---|
| `--keep-log` | Keep the disk log of this server and process it again from the time of the backup. **Use this if the log is intact**, for example when only ClickHouse is damaged: no event is lost. Waiting events of both the server and the backup are kept |
| `--with-version` | Also go back to the version that made the backup |
| `--new-key` | Accept another `SECRET_KEY`, and lose what the old one encrypted |
| `--yes` | Do not ask |

Without `--keep-log`, events from after the backup are gone from the databases.
After such a restore, backups from before it no longer fit the log, and
`--keep-log` refuses them.

The data from before is kept, as databases `analytics_before_...` and files
`*.before-...` in the data volume, also after several restores. It needs disk space.
When everything works and you do not need it any more:

    ./analytics restore --finish

If a restore is interrupted while it switches, the app stays stopped, and `install`,
`backup` and `update` refuse to work, because some parts are old and some new. Go on
with:

    ./analytics restore --continue

Whoever was deleted after the backup, for example on a privacy request, is back
after a restore. Delete them again.

After a restore the server makes all sessions again from the events, within minutes. Until then
queries about sessions are slower.

### Restored databases
A restore fills databases with the name `analytics_new` next to the current ones, and exchanges the
names at the end. Whatever has the name of its database inside then names one that does not exist.
ClickHouse goes on by the ids of the tables, until it restarts or a new version changes the object. In
ClickHouse this is the view `sessions_from_events`: until v0.2.2, `restore.sh` left it as it was. After a
restart of ClickHouse new events made no sessions, without an error, and since the update to v0.2.2
every insert failed first and went through without its sessions. `restore.sh` makes the view anew now,
also in the data that was replaced, and the app looks at it at each start, before the migrations.

What else only a restored or moved database has, for whoever writes the next migration:

| | |
|---|---|
| ClickHouse: views, dictionaries, `joinGet`, `dictGet` and `Distributed` in a table | They keep the name of the database. Only the view exists today. `restore.sh` warns if it finds another one |
| ClickHouse: changes of rows that were not done (`system.mutations`) | A backup that could not clone the tables has them. Those that correct persons ask `analytics.` a table that may be gone, and the next migration waits for them without end: see `until_rewritten` in `crates/core/src/schema.rs`. `KILL MUTATION` ends them |
| ClickHouse: the table `person_overrides_folding` for corrections of persons | Can be in the backup, half filled. The job deletes it before it begins |
| ClickHouse: tokens of earlier inserts | Are gone, so an insert that is repeated can be stored twice until rows are merged. A restored log has a new id for this |
| ClickHouse: settings of a table | Are those from when it was made, not of `compose.yml` |
| Postgres: rights and settings of the database itself (`GRANT CONNECT`, `ALTER DATABASE ... SET`), and roles | Are not in the backup. The app needs none. Whoever made some, for a reader of their own, has to make them again |
| Postgres: owner of all tables | Is `analytics`, whoever it was before |
| Postgres: extensions | Are those of the image that restores, `pg_trgm` can be newer. Indexes are made anew |
| Postgres: internal numbers of tables (`oid`), and statistics | Are new. Nothing may keep an `oid` |
| Postgres, moved from PostHog: rows that no version of this program would have written | A new `CHECK`, `UNIQUE` or `NOT NULL` can refuse them. Add it only after a statement that makes such rows right |
| Postgres, moved: numbers of rows | Go on after those of PostHog and have gaps. Projects and environments can have other numbers than in a new installation |
| `analytics_before_...` | The replaced data stays next to the current until `restore --finish`. A query on `system.tables` or `system.parts` needs `database = currentDatabase()` |

### On a new server
1. Clone the same version as in [install.md](install.md), and put your saved `.env`
   into `deploy/`.
2. If the backups are not in S3, copy the backup folder to `BACKUP_DIR`.
3. `./analytics install`, `./analytics backups` to see the list, then
   `./analytics restore <backup>`.

If a database is too damaged to start, `docker compose down` and remove only its
volume (`docker volume rm re-posthog_clickhouse-data`), then the same: `install` and
`restore <backup> --keep-log`.

## Deleting a person

A person that is deleted with their events is gone from the pages at once, and the events a little
later; a weekly job removes the rest from the disk. While this instance moves from PostHog, and for
30 days after the cutover, it keeps a hash of each of their distinct ids, so that another copy does
not bring the events back. `migrate close` removes these hashes earlier. More:
[migration.md](migration.md#what-is-remembered-of-deleted-people).

## Deleting a project

A project, an environment or an organisation that someone deletes is gone at once for everyone.
Its data stays for 24 hours, and events that apps still send are stored too, so that nothing is
missing if it comes back. Until then an instance admin can bring it back with
`POST /api/instance/deletions/<id>/cancel/`; the list is at `GET /api/instance/deletions/`.

Then the job `data.delete_due` deletes everything with the ids of its environments from Postgres,
ClickHouse and the files, and counts what is left. The state is `done` only if that is nothing. If
the server stops or a database is away, it goes on later. It waits while a migration is open, and
while events that may be of the project are set aside on the disk. That is some minutes, but as long
as it takes if they are of a newer version of the server.

- The first environment of a project cannot be deleted while it has others, because the dashboards
  and insights of the whole project are kept with it. Delete the project instead.
- Recordings can no longer be opened at once. Their files are erased within 7 days. If ClickHouse has lost
  other rows of the same file, for example after a restore, it can take up to 60 days.
- The disk log keeps what was sent for about two days after it was processed. Nothing reads the
  events of a deleted project from there again.
- Damaged events that nobody can read any more stay for up to 30 days:
  [Events that cannot be read](#events-that-cannot-be-read).
- Backups keep the data until they expire. Files that a batch export wrote elsewhere stay there.
- The row in the list stays, with the name of the project and the id of the user.

## Accounts
- The first account manages the server. `./analytics make-admin <email>` lets another one do so too.
- Whoever manages the server can make more organisations, with "New organisation" in the menu of projects. With `SIGNUP_ENABLED=true`,
  everybody can.
- `./analytics reset-password <email>` prints a link for someone who cannot sign in and gets no mail.
- Everybody can change their e-mail address and delete their account in the settings. The only owner of an organisation, and
  the last one who manages the server, first has to choose somebody else.

## Privacy
- Recordings show pages of other people. The player loads pictures, fonts and stylesheets from the servers that the
  recorded page names, as PostHog does. They see the IP address of whoever watches, but not which recording it is, and a
  stylesheet can read parts of the recorded page and send them to its server. This is also so for shared recordings. Whoever
  does not want it presses "Block pictures, fonts and styles from other servers" in the player, once in each browser. Scripts
  of the recorded page never run.
- Whoever has the link of a shared recording sees the recorded page, its console messages and its requests, but no events
  and nothing about the person. PostHog's page shows no events either: its server refuses that question for a link
  (`sharing_enabled_actions` in `posthog/api/query.py`, version of the reference, read and not run).
- Anybody can ask for a new password for an address that they know. An address gets at most 10 such mails at once, then one
  every 5 minutes. While somebody uses them up, its owner has to wait too, unless they have signed in from that place
  before. An admin of the organisation can make a link at any time.
- The token of a project is public, as it is in your pages. With it, anybody can send events and invent persons and names of
  events, but read nothing except flags, surveys and settings of the SDK. As in PostHog, there is no limit on events.

## Large and slow requests
All that is still on its way to the app shares 192 MB: events, recordings, logs, flags and the API. For events, recordings
and logs that also covers what a body becomes, until it is on the disk. Flags and the API get at most 64 MB of it together,
logs 96 MB, and events always have a quarter that no other kind can take.
- **Normally** a body may pause for 30 s and take 120 s. A recording of 1 MB arrives at 9 KB/s, one of 5 MB at 44 KB/s.
  posthog-js itself gives up after 60 s.
- **When half of it is used**, a body must bring 10 KB in 5 s (2 KB/s).
- **When five eighths are used**, it must not pause for 2 s either.
- A body of up to 64 KB, such as events that a page sends when it is left, has 10 s before both, and is not refused for the
  share of its address.
- **While half is used**, one public address gets at most a quarter of all.
- Very large uploads take turns: 3 of 24 MB can arrive at the same moment, or 50 of 1 MB. Others get 503 and come later.
- Small values take many times the memory of their text: an empty span has 2 bytes in protobuf and takes over 300. So
  uploads count with what they take once they are read, before that happens. One that alone would take more than its kind
  may use gets 413, and is not worth sending again:

  | | Largest upload, unpacked | And at most |
  |---|---|---|
  | Events, recordings | 25 MB, on `/i/v1/` 50 MB | 100,000 events or parts of a recording |
  | Logs and spans | 16 MB, and 8 MB as sent | about 72 MB in memory: 8,192 rows with 20 attributes, as the OpenTelemetry Collector sends them, fit. With `send_batch_max_size: 8192` it never sends more |
  | AI spans | 25 MB | 300,000 values, 1,000 spans |
  | Flags | 4 MB | 100,000 values |
  | MCP | 1 MB | 20,000 values |
- What has to go gets 503 with `Retry-After`, or 408 on `/i/v1/`. SDKs send it again, see
  [client-behaviour.md](compat/sdk/client-behaviour.md). A small request waits up to 4 s for room before that.
- The head of a request can have 32 KB, then the answer is 431.

**Connections** share 128 MB: 16 KB for one that nobody uses, so about 8,000 of them, and more while a request or an answer
is on its way. When there is no room for a new one, others close: first those of addresses that have more than half of what
each could have, or over a sixteenth of the room, then idle ones, then those whose request does not come, then the slowest.
Such an address gets a new connection only in place of one that it has, and none if it has over 640 KB, which no browser
reaches. The same happens when the kernel has over 96 MB for the connections, such as answers that nobody takes. With a
proxy in front (`TRUSTED_PROXIES` over 0) no address goes first, since all connections come from the proxy. The app speaks
HTTP/1.1 only. Its buffers for a connection are small: without a proxy, a client 100 ms away sends at most about 1.3 MB/s,
and gets half of that. A recording of 20 MB then takes 16 s. With a proxy on the same machine this does not matter.

During such an attack from many addresses, a browser that connects directly can lose something too: with several new
connections at once, the last one can close the first before its request has come, and the rest of a large answer can be cut
off for a slow client. With a proxy in front, the first cannot happen.

With 64 MB for flags that were read, and about 100 MB when nobody asks, all of this is at most about 480 MB of the 768.

`TRUSTED_PROXIES` has to be right for the share of an address. Without it all clients come from the proxy. A private address
has no share. If it is a public one, such as that of Cloudflare, all clients together count as one, and large requests are
refused earlier while memory is short. An IPv6 address counts together with its /64. People behind one public address, as in
an office, share what it gets: one of them who uses it up is in the way of the others, but only while there is no room.

**The memory of Traefik** is not part of this. It takes heads of up to 1 MB for each connection before the app sees anything.
From version 3.8 it can be told to take less, in its own file: in Dokploy *Traefik File System*, `traefik.yml`, then restart
Traefik. This is for all sites behind it, so another site that needs larger heads decides the number:

    entryPoints:
      websecure:
        http:
          maxHeaderBytes: 32768
        transport:
          respondingTimeouts:
            readTimeout: 120s

Add the same to `web`, and keep what is already there. Older versions do not start with a setting that they do not know;
`docker exec dokploy-traefik traefik version` shows yours. `readTimeout` is for the whole request: a shorter one breaks large
uploads of phones.

## Events that cannot be read
If a disk loses data, some events that wait on it can become unreadable. The server first reads out every event that is
still whole, before and after the damage, and stores it as usual. Only the rest is kept, as files in `DATA_DIR`:

- `ingest/parked/*.damaged`: events of a project that kept failing, whose file was damaged.
- `ingest/waiting/*.damaged`: the same for exceptions that waited for their source maps.
- `ingest/unreadable/*`: single records of the log.

**They are deleted 30 days after they were found**, because they can hold personal data. Until then the page "Instance"
shows a warning with their number, size, and the day on which the first one goes, and the log of the server repeats it
every day. For Prometheus: `ingest_unreadable_files` and `ingest_unreadable_bytes`; more than 0 is worth an alarm.

To keep them, copy them to another place before that day, with their times:

    docker compose cp --archive app:/data/ingest/unreadable ./unreadable
    docker compose cp --archive app:/data/ingest/parked ./parked
    docker compose cp --archive app:/data/ingest/waiting ./waiting

The copy holds events of people, so protect it, and think of it when somebody asks for a deletion: the server does not
know it. Files without the ending `damaged` in `ingest/parked` and `ingest/waiting` are fine and only wait. Events of a newer version of
the server are never deleted: they wait until that version runs again.

## Exceptions that wait for their source maps
Loading scripts and source maps from a slow server can take minutes. Such an exception waits in `DATA_DIR/ingest/waiting`,
as safe as in the log, and everything else goes on. After 5 minutes, or when too many wait, it is stored with its issue but
without source code. The page "Instance" shows how many wait and since when; for Prometheus: `ingest_exceptions_waiting`
and `ingest_exceptions_waiting_seconds`. An alert on the number of exceptions looks at what is stored at that moment, so it
can miss one that still waits.

## Memory and CPU
The budget: the whole stack under 2 GB and the app under 200 MB when idle, and 500
events a second on 2 CPUs and 4 GB. Measured on 2026-12-23 with the three services of
`compose.yml`, held to 2 CPUs and 4 GB in all, on a virtual machine with an AMD EPYC:

| 15 million events stored | ClickHouse | Postgres | App | All, highest at one time | CPU of all, average |
|---|---|---|---|---|---|
| Idle | 191 MB | 36 MB | 27 MB | 246 MB | 2.7 % |
| 5.8 events a second (15 million a month), and queries | 342 MB | 56 MB | 32 MB | 416 MB | 67 % |
| 500 events a second for 5 minutes, and queries | 483 MB | 66 MB | 67 MB | 588 MB | 77 % |
| Idle after that | 225 MB | 64 MB | 47 MB | 336 MB | 2.7 % |

This is the release build of commit `1107cf16`. The first two rows and the last two are from two
machines, each with the 15 million events.

Memory is without page cache, which the kernel takes back when it is needed; `docker stats`
shows more. 100 % is one CPU of two. "Queries" is one person who opens a trend, a funnel,
a retention and two SQL queries over all 15 million events one after the other, without
the cache; they cause most of the CPU time. On an empty stack the same 500 events a
second took 19 % and 335 MB, in an earlier version.

- All 150,000 events of the burst were stored exactly once. The newest one that a query
  shows was 3.1 s old (median), at most 6.1 s.
- Answers during the burst, p50 / p95 / p99: `/e/` 2.7 / 131 / 371 ms, `/flags/`
  0.6 / 2.4 / 4.5 ms.
- Held to the time of 0.8 CPUs, to stand for two slow ones (an assumption, not compared
  with a slow machine), the same load also passed in an earlier version: nothing missing or doubled, 494 MB and
  68 % of a CPU during the burst, newest visible event 4.1 s old (median), at most 8.3 s,
  `/e/` 21 / 85 / 143 ms, `/flags/` 4.5 / 60 / 66 ms.
- Longest queries during the burst: a trend by hour 0.7 s, a funnel 1.6 s, counting events and
  people by event over all 15 million events 3.8 s, the newest 100 events by SQL 0.25 s.
- With the gate (`compose.gate.yml`, off by default), in an earlier version: 10 MB more when idle and 24 MB at
  500 events a second, where it takes 5.5 % of a CPU.

To repeat it, on a machine with nothing else to do and Docker:

```
tools/test/run budget --events 15 --minutes 5              # 45 minutes: build, fill in the events, measure
# On two machines at the same time: --only idle,average and --only "burst,idle after the load"
tools/test/run budget --events 15 --minutes 5 --cpus 0.8   # like two slow CPUs
tools/test/run budget --minutes 2 --gate                   # empty stack, with the gate
```

It fails if a budget is exceeded, an event is missing or doubled, or a request is refused.

What an idle ClickHouse does with its defaults is wake up. Two settings in `compose.yml`
are about that. Before them it took 4.9 % of a CPU (on a desktop PC), now 1.5 % (above):

| Setting | Why |
|---|---|
| `async_insert_threads` = 0 | 16 threads that wake up 100 times a second to collect small inserts. The app collects events itself and sends `async_insert = 0` |
| `asynchronous_metrics_update_period_s` = 60 | Statistics about itself, once a second by default |

To change a limit, set `APP_MEMORY`, `POSTGRES_MEMORY` or `CLICKHOUSE_MEMORY` in
`.env`, such as `CLICKHOUSE_MEMORY=6g`, and run `install`. ClickHouse uses up to 80 %
of its limit. One query can use 1 GB; that is in `compose.yml`.

Settings that must stay, because events could get lost or doubled without them:

| Setting | Why |
|---|---|
| `non_replicated_deduplication_window` (tables) | Drops a batch that is sent again after a crash. Off by default |
| `insert_deduplicate = 1` (profile) | Turns that on. Also the default, written down so that it stays |
| `fsync_after_insert`, `fsync_part_directory`, `min_compressed_bytes_to_fsync_after_merge` (tables) | The app deletes events from its log once ClickHouse has them. Without fsync, a power cut in between loses them |

One case stays open. If the disk of ClickHouse dies in the moment in which it puts a batch in place,
ClickHouse can say that the batch is stored although it is not: it only writes the error to its own
log, as `Cannot fdatasync`. The events of that second or so are then missing after the restart. They
stay in the log of the app for 48 hours after they were processed, or less if it needs the room. What
helps is a healthy disk, and a backup: `restore <backup> --keep-log` processes again what the log
still has since that backup.

The rest of the configuration is only about size.

## When people ask for too much
Queries never hold up events. Two queries run at a time, a third one for somebody who has nothing
running and has waited 3 seconds, and the others wait their turn. A query over the whole JSON of
the events runs one at a time. People wait up to 15 minutes for their turn. One query gets 700 MB and 60 seconds, and all of them together
1.1 GB, so that ClickHouse keeps room for events. A query that needs more runs again with one
thread, which needs less, or alone if others had the memory, and then ends with a message that
says so. When somebody closes the page, their queries stop within a second.

Measured with `tools/test/run queries`: the whole stack with 2 CPUs and 4 GB, 15 million events, 500
new events per second for a minute, and queries over all properties of all events. p99 in ms:

| Open queries | `/e/` | `/flags/` | Until all events are visible | ClickHouse, without page cache |
|---|---|---|---|---|
| none | 93 | 3 | 0.3 s | 319 MB |
| 1 | 66 | 7 | 1.6 s | 328 MB |
| 5 | 51 | 8 | 0.7 s | 604 MB |
| 20 | 93 | 6 | 2.1 s | 466 MB |
| 20 that each need more memory than there is | 60 | 8 | 1.0 s | 1119 MB |

No event was refused, lost or doubled.

The same with the time of only 0.8 CPU, on another machine (`--cpus 0.8`). Here too, no event was refused, lost
or doubled, but flags get slower. The disk was slow there, also without queries:

| Open queries | `/e/` | `/flags/`, median | `/flags/` | Until all events are visible |
|---|---|---|---|---|
| none | 1143 | 0.7 | 60 | 0.4 s |
| 1 | 1247 | 12 | 71 | 4.0 s |
| 5 | 882 | 46 | 340 | 18.0 s |
| 20 | 680 | 39 | 262 | 15.2 s |
| 20 that each need more memory than there is | 312 | 25 | 101 | 4.6 s |

Over 90 million events in ClickHouse alone (2 CPUs, 2 GB, `insight-speed pressure`), on a slow machine: no
insert failed in any case, and the longest took 2.1 s. While one person had 20 such queries open, a
small question of somebody else took 3 to 4 s. Three people with a slow query each take all
places, so a fourth one waits until a query ends: 22 s there. If ClickHouse does refuse an insert,
the app keeps the events in its log and sends them again until they are stored.

## When a person cannot be changed for a moment
**Known limit.** A change of a person or group (a property, merge, split or deletion) waits while a batch of events
of the same project changes persons. After 20 seconds it ends with status 503 and "Persons of this project are being
changed. Try again." Nothing is lost: events go on, and what was typed stays in the dialog. Trying again helps. If
many persons are deleted at once, some may be gone already, and the next try takes the rest.

This needs a slow disk and many events of persons that are not in memory. In a test with a million persons, 500 events
a second of random ones among them, and a very slow disk, a batch took 17 s (median), and 22 of 60 changes ended this
way. On a faster disk the longest wait of 8 changes was 2.6 s, and usually it is less than 0.1 s.

The log has no line for the 503 itself. It shows the cause: `slow statement` with `SELECT distinct_id, person_id`. If
`ingest_lag_seconds` grows too, the disk is too slow for that many events.

## If merges fail for memory
ClickHouse puts small parts of a table together in the background. For that it holds a piece of each
part in memory, and very large events (AI prompts of many MB) make these pieces large. A merge that
runs out of memory is tried again and again, and meanwhile inserts and questions find none.

This has not happened with 2 GB: 400 parts with 150 events of 8 to 25 MB became 4 within 20 seconds,
beside 500 new events a second. No merge failed, and the largest needed 709 MB. To look, open a
client:

```sh
docker compose exec clickhouse sh -c \
  'clickhouse-client -u "$CLICKHOUSE_USER" --password "$CLICKHOUSE_PASSWORD" -d analytics'
```

```sql
SELECT table, count() AS merges, countIf(error = 241) AS without_memory,
    formatReadableSize(max(peak_memory_usage)) AS most
FROM system.part_log
WHERE event_type = 'MergeParts' AND event_time > now() - INTERVAL 1 HOUR
GROUP BY table;
```

If `without_memory` keeps growing for `events`, let it merge fewer parts at once. This works at
once, without a restart, and stays:

```sql
ALTER TABLE events MODIFY SETTING max_parts_to_merge_at_once = 10;
```

The largest merge then needed 475 MB in the same test, with more merges and somewhat slower inserts
(median 159 instead of 127 ms). `ALTER TABLE events RESET SETTING max_parts_to_merge_at_once` takes it
back. If that is not enough, give ClickHouse more memory with `CLICKHOUSE_MEMORY` in `.env`
and run `install`.

## Deletes that ClickHouse loses
Found with ClickHouse 26.8.72.6: if several `DELETE FROM` or `ALTER TABLE ... UPDATE` for one
table are sent at the same time, one can be lost. It returns without an error and
`system.mutations` says `is_done = 1`, but the rows stay as they were, for good. The same
statement sent again works. With 8 clients it hit 6 of 720 deletes and 9 of 720 updates,
with 2 clients none of 720. Changes that only wait for each other are safe.

It looks like this: each change gets a number, and is added to the list a moment later. If
one with a higher number is picked up in between, the table counts as changed up to that
number, and the lower one is never done. The log of the server shows this order.

So the app deletes with `ClickHouse::delete_rows` in `app_core`, which looks if the rows
are gone and repeats the delete, and nothing is noted as deleted before that. The jobs
that change stored events check in the same way, and one at a time. If you delete rows by
hand, count them afterwards.

To see if a new version still does it, with the image of `compose.yml`; an empty list
three times in a row is a good sign:

    docker run -d --rm --name lost --memory 2g -e CLICKHOUSE_SKIP_USER_SETUP=1 <image>
    docker exec -i lost bash <<'EOF'
    for round in 1 2 3; do
      clickhouse-client -n -q "DROP TABLE IF EXISTS t SYNC;
        CREATE TABLE t (id UInt32) ENGINE = MergeTree ORDER BY id;
        INSERT INTO t SELECT number FROM numbers(240)"
      for client in 0 1 2 3 4 5 6 7; do
        for n in $(seq 0 29); do
          echo "DELETE FROM t WHERE id = $((n * 8 + client)) SETTINGS lightweight_deletes_sync = 1;"
        done | clickhouse-client -n &
      done
      wait
      clickhouse-client -q "SELECT groupArray(id) AS lost FROM t"
    done
    EOF
    docker stop lost

## Sessions

The ClickHouse table `sessions` makes queries about sessions fast. It is made from `events` and
has nothing of its own. Every insert into `events` adds to it. If that fails twice, the events are
stored without it, their sessions are written down in `sessions_changed`, and the log says `events
are stored without their sessions, which are made later`. A job makes them again within minutes,
however old they are, and until then queries read the events. Another one compares the last three
days with the events once a day. If it repairs something, the log says `sessions differed from
their events and are made again`.

Known limit: if ClickHouse is killed in the very moment in which it stores a batch, a session can miss
events of that batch, although the events are there. The daily check repairs this for events of the last
three days. For events with an older date the session stays wrong until all of it is made again with
`/analytics sessions rebuild`, see below, or a migration ends.

After an update from a version without the table, or with an older form of it, and after a migration
from PostHog, the server fills it in the background, day by day. Until that is done, queries read
the events and are slower. While a migration is open, from the first copy until `cutover --finish`,
it does not begin. To make all of it again: `docker compose exec app /analytics sessions
rebuild`.

Measured with 30 million events in 60 days, ClickHouse with 2 CPUs and 2 GB, with the statements
of the server run by hand while events arrived and the page of web analytics loaded: about 4
minutes. A day of half a million events needed 0.18 GB, and a million events at once, which is the
most that it takes in one step, 0.7 GB. All inserts of events went through, 0.3 s in the middle and
1.4 s at most. Web analytics for 7 days was there after 105 s instead of 8 s.
"Pages" for 30 days is at the limit of memory meanwhile: alone it took 46 s and 669 of 700 MB, and
beside other queries it can fail until the table is filled.

## Disk for recordings

Recordings are the largest part of the data for most projects. They are files in `DATA_DIR/blobs`, or in S3, and are
deleted after 30 days if nobody changes that, except those in playlists. Measured on 2026-12-23 with
`cargo run --release -p app-api --example recordings_load`, everything synthetic:

| | In files | In ClickHouse | For each |
|---|---|---|---|
| 10,000 recordings of a minute, one page each | 211 MB in 42 files | 10 MB | 22 KB |
| One hour of use, as posthog-js compresses it by default | 1.9 MB | | 1.9 MB |

Real pages are often larger than these: each page that is opened is recorded as a whole, with its styles. Pictures are
not in it, only their addresses, except canvases if they are recorded. So plan with your own numbers, or with these
guesses for 30 days, where the size is that of one recording:

| Recordings a day | 0.2 MB (small pages, about 5 minutes) | 1 MB (large pages) | 5 MB (long use of an app) |
|---|---|---|---|
| 100 | 0.6 GB | 3 GB | 15 GB |
| 1,000 | 6 GB | 30 GB | 150 GB |
| 10,000 | 60 GB | 300 GB | 1.5 TB |

A backup folder needs the same once more, since all backups together have each recording once. After a week, the size of
`DATA_DIR/blobs` times four is about what 30 days need, and
`SELECT count(), avg(size) FROM session_replay_events` in the SQL editor gives your number and size. To need less, use
the settings of session replay: record only a part of the sessions, or only those longer than some seconds, or keep
them for a shorter time.

## State and numbers
Someone who manages the installation finds "Instance" at the bottom of the menu: versions, how far ingestion is
behind, the size of the log, disks and jobs, and which file says where addresses are. The same as JSON: `GET /api/instance/status`.

`GET /_metrics` has the numbers of all modules for Prometheus. It needs a personal API key of an instance admin with
full access, as a bearer token:

    scrape_configs:
      - job_name: analytics
        metrics_path: /_metrics
        authorization: { credentials_file: /etc/prometheus/analytics-key }
        static_configs: [{ targets: ["analytics.example.com"] }]
        scheme: https

Worth an alarm: `log_level` of 2 or more (0 fine, 1 half full, 2 nearly full, 3 full), `log_refuses_writes`,
`ingest_lag_seconds`, `ingest_stopped`, `disk_free_bytes`, `postgres_up`.
