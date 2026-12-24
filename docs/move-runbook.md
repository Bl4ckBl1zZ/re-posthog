# The move from PostHog, step by step

For a self-hosted PostHog that runs under Dokploy, and this product beside it on the same server.
Follow it from top to bottom. [migration.md](migration.md) explains what happens with each kind of
data, [install.md](install.md) the installation.

The old instance is only read. Nothing is deleted there. You decide three times, at
**DECISION 1, 2 and 3**. Until decision 2, going back costs nothing, and nobody notices anything: do steps 1 to 5
early, days before the rest if you like, and repeat the copy as often as you want. **The step that counts is
decision 2.** From there every event of your apps and every flag comes from the new instance. Who will notice what is
[below](#what-people-notice). To see long before what would not come over:
[move-early-check.md](move-early-check.md).

| Step | Time | Old instance |
|---|---|---|
| 1–3 Prepare, install, settings | an hour of yours | One short interruption, when it gets a second name |
| 4 `check` | 1–10 minutes | Read |
| 5 `copy`, also with `--events`, `--recordings`, `--logs` | see [How long](#how-long-it-takes) | Read, with a speed limit |
| 6 Mirror and switch | 15 minutes of yours | Gets a copy of every event from here |
| 7–8 Copy again, `verify` | see below | Read |
| Cutover | minutes | Read |
| 9 Do by hand what cannot be copied | up to an hour of yours | Not touched |
| 10 Keep both | two weeks | Gets a copy of every event |

**State of this page:** all its commands were run as they stand here on a test server, from the first to the last,
with a few made-up events beside a stand-in for PostHog. What is said about a Cloudflare Tunnel was tried in a Dokploy with a small nginx in the place of `cloudflared`, **not with a real tunnel**. The switch of the address was tested apart from them, in a
Dokploy. Not yet run: the page beside a whole, real PostHog.

Replace these names everywhere on this page:

| Name | Meaning |
|---|---|
| `analytics.example.com` | The address that your apps send to today, and later too |
| `old.example.com` | A second address for PostHog, which stays with it |
| `new.example.com` | An address of its own for the new instance. Its domain in Dokploy stays, also after the move |
| `posthog-abc123` | The *App Name* of PostHog in Dokploy |
| `analytics-def456` | The *App Name* of the new service in Dokploy |

## 1. Prepare

**Do not update PostHog until the move is over.**

**First look at the domain of PostHog in Dokploy.** Is its *HTTPS* on? Then follow this page as it is. **If it is off, a tunnel such as that
of Cloudflare brings the requests.** Then these differ, and later steps say it again:

- In step 1 below, make no address (A or AAAA record) that leads to the server. Give both names the same way into the tunnel as
  `analytics.example.com` has: the same kind of record, or a *public hostname* of the tunnel with the same service behind it.
- Leave *HTTPS* off for each domain that you add in Dokploy. With HTTPS on, the page redirects to itself for ever.
- You still open all addresses with `https://`.
- Write down the record of `analytics.example.com` in Cloudflare now: type, target, and whether the cloud is orange. See
  [below](#the-record-in-cloudflare).

1. In DNS, point `old.example.com` and `new.example.com` to the server.
2. In Dokploy, give PostHog the second domain `old.example.com`, for the same service and port as its
   first one, and deploy it. PostHog does not answer for some seconds. Dokploy also fetches its
   files again: if it follows a branch, set it to the commit that runs now first.
3. Open `https://old.example.com` and log in there. Make a *personal API key* that may read all
   projects, and keep it for step 3. It is only used to compare numbers.

All commands on this page run in **one terminal of the server, as root** (SSH, or in Dokploy *Web
Server*, *Terminal*). Start each new terminal with this:

```bash
OLD=posthog-abc123
NEW=analytics-def456
```

**Traefik.** It must be version 3.6 or later:

```bash
docker inspect -f '{{.Config.Image}}' dokploy-traefik
```

With an older one, `TRAEFIK_HOST` does nothing: step 6b would not switch the address, and updates would lose events. Then stop here:
a new Traefik concerns all sites of this server, so decide about it first.

**Memory.** Look at the column `available`:

```bash
free -h
```

| Needed by | Memory |
|---|---|
| The new instance, at most | 3.3 GB |
| The command that copies, at most | 1.5 GB |
| What must stay free, or the copy pauses | 3 GB |

| Available | What to do |
|---|---|
| 9 GB or more | Nothing |
| 5 to 9 GB | [Small mode](#only-with-5-to-9-gb-small-mode), in step 3. The copy is slower. Below about 7 GB it may pause often, and can stop after 15 minutes |
| Less than 5 GB | Do not start: enlarge the server for the time of the move |

The 3 GB that stay free keep PostHog alive. Do not lower them.

**Disk.** The new instance needs about what the old one uses for the same data, at most. These are
the sizes of events and recordings there:

```bash
docker exec -i "$OLD-clickhouse-1" clickhouse-client -d posthog --multiquery <<'SQL'
SELECT 'events' AS what, sum(rows) AS number, formatReadableSize(sum(bytes_on_disk)) AS on_disk,
  formatReadableSize(sum(data_uncompressed_bytes)) AS to_read
FROM system.parts WHERE active AND database = 'posthog' AND table = 'sharded_events';
SELECT 'recordings' AS what, uniq(session_id) AS number, formatReadableSize(sum(size)) AS to_read
FROM sharded_session_replay_events;
SQL
df -h /var/lib/docker
```

Free space needed = events `on_disk` + recordings + 10 GB, and once more the same for each backup that
you keep on this server ([operations.md](operations.md)). `check` compares it again.

## 2. Install beside the old one

Follow [install.md, Dokploy](install.md#dokploy), with these differences:

- Under *Environment*:

      PUBLIC_URL=https://new.example.com
      TRAEFIK_HOST=new.example.com
      HTTP_BIND=127.0.0.1:8001

  **Not the address of today.** `TRAEFIK_HOST` comes before every domain in Dokploy, so the new instance would
  take over at once.
- Under *Domains*, add only `new.example.com` now.
- **Behind a tunnel** (step 1), add the two lines of [install.md](install.md#behind-a-cloudflare-tunnel) too, and leave HTTPS off
  for `new.example.com`:

      TRAEFIK_HTTP_ENTRYPOINT=web
      CLIENT_IP_HEADER=CF-Connecting-IP

  Without the first one, step 6b changes nothing: PostHog goes on answering.
- Set `SMTP_URL` and `EMAIL_FROM` ([configuration.md](configuration.md)) if you can. Without mail, everybody without a
  password needs a link from you, and alerts by mail do not arrive.
- **Do not sign up.** The new instance must be empty. Your users come with the copy.
- Keep `SECRET_KEY` as it is from now on. What is copied is encrypted with it.

When it is deployed:

```bash
cd "/etc/dokploy/compose/$NEW/code/deploy"
./analytics status
```

**Countries, regions and cities.** New events get their place from a file. You have two choices, and
`check` says what each of them would lack:

- The free file: [install.md](install.md#3-countries-and-cities). Regions in web analytics stay empty with it.
- **The file that PostHog has on its own disk.** Regions and cities stay the same as before. It is
  GeoLite2 City of MaxMind: whether its licence allows you this use is for you to decide.

```bash
docker cp "$OLD-feature-flags-1:/share/GeoLite2-City.mmdb" - | docker cp - "$NEW-app-1:/data"
```

  Then set `GEOIP_DATABASE=/data/GeoLite2-City.mmdb` under *Environment* and deploy. It takes about 125 MB more
  of the app's memory. The file does not get newer by itself, and backups do not have it.

`./analytics status` must say `ready: 200` in the end. Dokploy replaces this folder at each deployment. If a
command says that the folder does not exist, run the `cd` again.

## 3. Logins and settings

**Two logins that can only read.** Their passwords are made here and go into the file below. In the
same terminal:

```bash
PG_PASSWORD=$(openssl rand -hex 24)
CH_PASSWORD=$(openssl rand -hex 24)
docker exec -i "$OLD-db-1" psql -U posthog -d posthog -v ON_ERROR_STOP=1 <<SQL
CREATE ROLE migrate LOGIN PASSWORD '$PG_PASSWORD';
GRANT USAGE ON SCHEMA public TO migrate;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO migrate;
SQL
docker exec -i "$OLD-clickhouse-1" clickhouse-client --multiquery <<SQL
CREATE USER migrate IDENTIFIED BY '$CH_PASSWORD' SETTINGS readonly = 2;
GRANT SELECT ON posthog.* TO migrate;
GRANT SELECT ON system.* TO migrate;
GRANT SHOW TABLES, SHOW COLUMNS, SHOW ROW POLICIES ON *.* TO migrate;
SQL
```

**The object store** has no login that can only read, so the command uses PostHog's own. It only
reads.

**The old secret keys.** PostHog encrypted second factors, passwords of destinations and flags with
its `SECRET_KEY` and `ENCRYPTION_SALT_KEYS`. They are taken from its container. If you have changed
one of them in the past, add the older ones by hand, separated by commas, as
`MIGRATE_SOURCE_SECRET_KEY_FALLBACKS`, and behind the first of `MIGRATE_SOURCE_ENCRYPTION_SALT_KEYS`.

This writes the settings. The file is outside the folder that Dokploy replaces, and only root can
read it:

```bash
old() { docker exec "$OLD-web-1" printenv "$1"; }
(umask 077; cat > "/etc/dokploy/compose/$NEW/migrate.env") <<END
MIGRATE_NETWORK=$(docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{println $name}}{{end}}' "$OLD-db-1" | head -1)
MIGRATE_SOURCE_POSTGRES_URL=postgres://migrate:$PG_PASSWORD@$OLD-db-1:5432/posthog
MIGRATE_SOURCE_CLICKHOUSE_URL=http://$OLD-clickhouse-1:8123
MIGRATE_SOURCE_CLICKHOUSE_USER=migrate
MIGRATE_SOURCE_CLICKHOUSE_PASSWORD=$CH_PASSWORD
MIGRATE_SOURCE_STORE_1_NAME=posthog
MIGRATE_SOURCE_STORE_1_ENDPOINT=http://$OLD-objectstorage-1:19000
MIGRATE_SOURCE_STORE_1_BUCKETS=posthog,posthog-files
MIGRATE_SOURCE_STORE_1_ACCESS_KEY=$(old OBJECT_STORAGE_ACCESS_KEY_ID)
MIGRATE_SOURCE_STORE_1_SECRET_KEY=$(old OBJECT_STORAGE_SECRET_ACCESS_KEY)
MIGRATE_SOURCE_SECRET_KEY=$(old SECRET_KEY)
MIGRATE_SOURCE_ENCRYPTION_SALT_KEYS=$(old ENCRYPTION_SALT_KEYS)
MIGRATE_SOURCE_SITE_URL=$(old SITE_URL)
MIGRATE_SOURCE_API_URL=https://old.example.com
MIGRATE_SOURCE_API_KEY=
END
grep -cE '^MIGRATE_[A-Z0-9_]+=.' "/etc/dokploy/compose/$NEW/migrate.env"
```

It must say `14`. Then enter the personal API key of step 1 behind `MIGRATE_SOURCE_API_KEY=`, without
quotes:

```bash
nano "/etc/dokploy/compose/$NEW/migrate.env"
```

An older PostHog stored recordings in a container named `minio`. If that is still there, add it as
`MIGRATE_SOURCE_STORE_2_…` with the same five settings.

The next two parts are only for those who need them, and need v0.1.1. Both were run once on 2026-12-24, together, with made-up data and a small stand-in for
PostHog: about 50 events and one AI event of 27.5 MB.

- **Shown:** the events with the two names were counted and not copied, and a new one was taken in after the switch. The large AI event was named, kept the
  move from its end, and came with the later copy.
- **Not shown:** a real PostHog, how fast a long copy is, and a pause for lack of memory: it never paused. The early check and the
  [way back](#going-back) were not part of this run. They were run without these two parts.

### Only with 5 to 9 GB: small mode

If step 1 showed 9 GB or more, leave this out.

```bash
cat >> "/etc/dokploy/compose/$NEW/migrate.env" <<'END'
MIGRATE_MEMORY_MB=1024
MIGRATE_MAX_MEMORY_MB=768
MIGRATE_MAX_THREADS=1
MIGRATE_COPY_MB_PER_SECOND=5
MIGRATE_LARGEST_AI_EVENT_MB=25
END
```

In Dokploy, also add `CLICKHOUSE_MEMORY=1536m` to the *Environment* of the new service, and press *Deploy*. Take it out again when the copy is done.

- **The copy of events is about three times slower.** It pauses while less than 3 GB are free. After 15 minutes of that it stops cleanly, and
  the same command goes on where it was.
- **Below about 7 GB it may pause often**, since the new instance, the command and the 3 GB together can need that much. How often was not measured. If
  it hardly gets on, enlarge the server: do not lower the 3 GB.
- **AI events over 25 MB, with their texts and files, are put aside.** The command names each one, and they block the end of the move. Later, with more memory, take
  `CLICKHOUSE_MEMORY` out in Dokploy, delete the line `MIGRATE_LARGEST_AI_EVENT_MB=25`, write `MIGRATE_MEMORY_MB=2560`, run
  `cd "/etc/dokploy/compose/$NEW/code/deploy"` since *Deploy* has made that folder new, and then `./analytics migrate copy --events` and
  `./analytics migrate verify --events` again. **Do that within 30 days of the event:** then PostHog
  forgets its texts, if nobody has set another time there.
- **Leave `MIGRATE_SOURCE_API_KEY` empty until a quiet hour.** With the key, `verify` makes PostHog calculate every insight.

### Only if you want to leave events out

To leave out events by name, such as those of a test that nobody needs, write the names with commas between them, exactly as PostHog shows them and
without quotes:

```bash
cat >> "/etc/dokploy/compose/$NEW/migrate.env" <<'END'
MIGRATE_LEAVE_OUT_EVENTS=old test event,load test finished
END
```

- **Do this before step 4.** After each change, `check` must run again.
- `check`, `copy` and `verify` count these events as "left out on the user's order". A name that no event has is a warning: look at the spelling.
- `check` lists the insights and cohorts that use them. Their numbers are lower for the time before the move, and `verify` does not compare those
  insights. It does not find those that use them only through the filter for test accounts, the length of sessions, or a cohort inside SQL.
- New events with these names are taken in as always, if your app sends them to the new instance.
- Names that begin with `$ai_` are not possible.
- If you take a name off the list later, `copy --events` copies all days again. That works as long as PostHog is still there.

## 4. Check

```bash
cd "/etc/dokploy/compose/$NEW/code/deploy"
./analytics migrate check
```

It reads for some minutes and changes nothing. The first line has the result:

| Result | Meaning |
|---|---|
| `CLEAN` | Go on |
| `WARNINGS` | Go on after you have read them. They say what will be missing or different |
| `BLOCKED` | Something would be lost, or somebody could do more than before. Each line under `STOP` says what you can do. See [What stops you](#what-stops-you) |
| `INCOMPLETE` | A question got no answer: see `NOT CHECKED`. A login may lack a right, or a store does not answer |

Solve a blocker in PostHog and run `check` again, or accept it by its number. Accepting means that you
take the loss that the line describes:

```bash
./analytics migrate accept 12
```

Look at two lines in the section `volumes`: `disk space needed, about` and
`free disk space at the new instance`.

Every command goes on if your connection breaks. `./analytics migrate log` shows it again. Ctrl-C or
`./analytics migrate stop` stops it, and the same command goes on where it was.

## DECISION 1: copy

*You need: no open blocker, and enough disk.* From here the old instance is read as a whole, for hours
if it is large. The copy reads at most 15 MB in a second and pauses while the server is busy. Your
apps and users notice nothing. To undo it, delete the new service and its volumes.

```bash
./analytics migrate copy
./analytics migrate copy --events
./analytics migrate copy --recordings
./analytics migrate copy --logs
```

- The first one brings people, projects, flags, insights and dashboards. It ends with
  `migrate copy for source "posthog"` and `CLEAN` or `WARNINGS`.
- The second one prints a line for each day: `environment 1, 2026-10-13: 325 events copied, 0 left
  out`.
- The third one can say that recordings are `too recent`. They come with the next copy.
- The last one brings logs and traces, if you use them.

**Who manages the server.** Whoever is *staff* in PostHog does so here too. `check` warns if nobody is. Then,
or to name another person, right after the copy:

```bash
./analytics make-admin you@example.com
```

**Compare now**, while nothing depends on it:

```bash
./analytics migrate verify --old-flags
./analytics migrate verify --events
```

What people do in PostHog meanwhile, and events of the last minutes, can differ: copy again, then compare
again. [Step 8](#8-verify) says how to read the result.

You can log in at `https://new.example.com` with your PostHog password now, and look around. (If a
passkey is your only second factor, set up an authenticator app at PostHog and copy again first.) **Change
nothing here yet**, and leave alerts and destinations off.

## DECISION 2: mirror and switch

*You need:*

- all of these copies, and `verify`, without an open blocker,
- behind a tunnel, `CLIENT_IP_HEADER` (step 2), or new events have no country,
- backups: [install.md](install.md#backups). From here on there is data that you made here,
- the list of people without a password (6c), and a time at which you can reach them.

From here your apps send to the new instance,
and it sends a copy of each event and recording to the old one. **Up to here, going back costs
nothing. From here, see [Going back](#going-back).**

**6a. Switch the mirror on.** In Dokploy, add this to the *Environment* of the new service, and deploy
it. Invent the marker, and never change it until the end:

    MIRROR_URL=https://old.example.com
    MIRROR_MARKER=move-2026

Test it with the token of one of your projects:

```bash
cd "/etc/dokploy/compose/$NEW/code/deploy"
TOKEN=phc_your_project_token
curl -sS -H 'content-type: application/json' https://new.example.com/batch/ \
  -d "{\"api_key\": \"$TOKEN\", \"batch\": [{\"event\": \"move_test\", \"distinct_id\": \"move-test\"}]}"; echo
sleep 60
docker exec "$OLD-clickhouse-1" clickhouse-client -d posthog -q "SELECT count() FROM events WHERE event = 'move_test'"
```

It must print an answer with `1` or `"Ok"`, and then `1`: the event has reached the old instance. If it
says `0`, wait a minute more and ask again. **Do not switch before it says 1.** This shows why nothing arrives, such as `no connection to the old PostHog`:

```bash
docker logs --since 10m "$NEW-app-1" 2>&1 | grep -i mirror
```

Then look at these, in this order:

- `MIRROR_URL` is wrong, or `old.example.com` has no valid certificate. The app checks it. `curl https://old.example.com/_health`
  on the server must work without `-k`.
- Something keeps the containers of this server from its own address. In a Dokploy on a server that has its public
  address itself, this worked without a rule of its own: with no `ufw`, with `ufw`, and with `ufw` and `ufw-docker`,
  where 22, 80 and 443 are open. Not tried: a provider that maps the public address to a private one, such as AWS, and
  Cloudflare in front of `old.example.com`.

**Behind a tunnel, also look which address the event has:**

```bash
docker exec "$NEW-clickhouse-1" clickhouse-client -d analytics -q "SELECT JSONExtractString(properties, '\$ip') FROM events WHERE event = 'move_test'"
```

It must be the public address of this server, since the event came from here. **If it is a private one** (`10.`, `172.16.` to `172.31.`,
`192.168.`), `CLIENT_IP_HEADER` is missing or wrong, and no event would have a country: do not switch yet.

**6b. Switch the address.** Both instances run all the time, and PostHog is not touched. Tested in a
Dokploy with 20 requests a second, there and back several times, in two runs: none of 2,964 failed, and the slowest took a second.
The old product was a small stand-in there and not a PostHog. More about it:
[install.md](install.md#an-address-that-another-product-has).

1. In the *Environment* of the new service, change these two lines, and deploy it:

       TRAEFIK_HOST=analytics.example.com
       PUBLIC_URL=https://analytics.example.com

   PostHog keeps its domain in Dokploy, but the new instance comes first, with the same certificate. **Do not delete that
   domain**: the way back needs it, and maybe the [record in Cloudflare](#the-record-in-cloudflare).
2. Look who answers:

```bash
cd "/etc/dokploy/compose/$NEW/code/deploy"
curl -sS https://analytics.example.com/_ready; echo
curl -sS -o /dev/null -w '%{http_code}\n' https://old.example.com/_health
```

The first one must say that the new instance is ready, the second one `200`. If PostHog still answers the first one, compare
`TRAEFIK_HOST` with its domain, and behind a tunnel look for `TRAEFIK_HTTP_ENTRYPOINT=web`. People log in again, once.
If PostHog is on another server, change DNS too. Then some apps go on sending to the old
instance for hours. Nothing is lost by that: the next copies bring it.

From now on, change flags, insights and dashboards **only in the new instance**.

**6c. Let in who has no password here.** Do this right after the switch, and tell these people before it. There is no
social login, no SAML and there are no passkeys here. People with a password use that. Two groups have none:

- who never had one at PostHog. `check` lists their numbers (`users who need a link to set a password`);
- whose only second factor is a passkey (`users with only a passkey as second factor`). Their password is not
  copied, since it would be enough alone here. Whoever sets up an authenticator app at PostHog before the last copy
  keeps the password and needs nothing. The others set one up here, after the new password.

This shows their addresses. In place of `0`, write the numbers of the second group from the newest `check`, such as
`4, 8`:

```bash
docker exec "$OLD-db-1" psql -U posthog -d posthog -c "SELECT id, email FROM posthog_user WHERE is_active AND (password = '' OR left(password, 1) = chr(33) OR id IN (0))"
```

**They are locked out until they have a password.** If the new instance can send mail (`SMTP_URL`), tell them to use
*Forgot password?*. If not, make a link for each of them. It works once, for an hour, so send it when the person is there:

```bash
./analytics reset-password person@example.com
```

## 7. Copy the rest

The address of the new instance has changed, so `check` runs first:

```bash
./analytics migrate check
./analytics migrate copy
./analytics migrate copy --events
./analytics migrate copy --recordings
./analytics migrate copy --logs
```

They bring what has arrived at the old instance since the first time. If the recordings are
`too recent`, wait 15 minutes and run it again. The same if some `could not be read, since a store did not
answer`: nothing of those is stored yet.

## 8. Verify

```bash
./analytics migrate verify --old-flags
./analytics migrate verify --events
./analytics migrate verify --recordings
./analytics migrate verify --logs
```

**The first one makes PostHog calculate each saved insight fresh**, one after the other, under PostHog's own limits. It
waits while the server is busy, but a large insight is work for PostHog as if somebody had opened it. A quiet hour is best.

All of them must end without an open blocker. In the first one, look at these:

- `Numbers of insights`: `compared` and `equal` are the same number. `not empty` says how many of them
  prove something. For other days than the last 30 add `--from 2026-01-01 --to 2026-01-31`. A later
  `verify` that cannot ask the old instance keeps this result, with its time as `last comparison`.
- `Flags`: no differences.

If something is blocked, first run the matching `copy` and this `verify` once more. Most differences are
events or changes that have just arrived. The copy also replaces recordings that `verify` calls damaged.

## DECISION 3: cutover

*You need:* `verify` *without open blockers, and no app that still sends to the old address.* This ends
the migration: alerts, subscriptions and destinations start here. So that people do not get everything
twice, **switch them off in PostHog first**: its alerts, subscriptions and destinations.

```bash
./analytics migrate cutover
```

It must say `Nothing is open. Run it again with --finish`. Otherwise it lists what is open. Under `Not copied yet` it
names logs and spans that nobody has copied, and how many. `--finish` would copy them, but then the end takes longer:
do it before, with the commands that it names. Then:

```bash
./analytics migrate cutover --finish
```

It copies and compares once more and says:

    The migration is finished.
    Started: 3 alerts, 2 subscriptions, 5 destinations.

If it says `SOME CLIENTS STILL SEND TO THE OLD INSTANCE`, run the same command again a day later.

**Web analytics is slow until now**, from the first `copy --events` on. Its numbers are right, but it reads all
events instead of the table `sessions`, which the server makes only when the migration is finished. For 30 days
and 15 million events a month, "Pages" took 46 seconds and "Channels" 87, and "Pages" can fail for lack of memory
when much is asked at once. Seven days work.
The server begins with the table within five minutes after `The migration is finished`, or later if it is still
changing events, such as for merged persons. 30 million events took 4 minutes. This says `ready` when
web analytics is fast:

```bash
docker exec -i "$NEW-clickhouse-1" clickhouse-client <<'SQL'
SELECT if((SELECT count() FROM analytics.sessions_ready) > 0
    AND (SELECT count() FROM analytics.sessions_changed) = 0, 'ready', 'not yet');
SQL
```

## 9. Do by hand what cannot be copied

1. **Work through the list that `cutover --finish` prints**, with the names of what is meant. What each
   point means: [migration.md](migration.md#do-these-things-by-hand-after-the-move).
   `./analytics migrate log` shows the list again, as long as no other command has run.

2. *Behind a Cloudflare Tunnel, leave this out:* the certificate is at Cloudflare, and the domain stays at PostHog.
   **Then never delete `new.example.com` in Dokploy:** this domain connects the new instance to Traefik. Without it, nothing answers any more.
   The certificate: before it ends (90 days at most), the domain must belong to the new service. In Dokploy, remove
   `analytics.example.com` from PostHog, leave `old.example.com`, and deploy PostHog. Then add
   `analytics.example.com` to the new service for `app`, port 8000, with HTTPS, and deploy that.

## 10. Two weeks later: close

Keep PostHog running and the mirror on for two weeks. If all is well:

1. In Dokploy, remove `MIRROR_URL` and `MIRROR_MARKER` from the new service, and deploy it.
   **From here, new events are only here.**
2. Give up the way back. This also removes what is remembered of deleted people, and the only record of values
   that the copy has replaced (table `migration_replaced`). Look at it first if something seems to be missing:

```bash
cd "/etc/dokploy/compose/$NEW/code/deploy"
./analytics migrate close
```

   At its end its container is removed too, which had PostHog's passwords and keys in its environment.

3. Remove the logins and the settings with the old secrets:

```bash
docker exec -i "$OLD-db-1" psql -U posthog -d posthog -c 'DROP OWNED BY migrate; DROP ROLE migrate;'
docker exec "$OLD-clickhouse-1" clickhouse-client -q 'DROP USER migrate'
rm "/etc/dokploy/compose/$NEW/migrate.env"
```

4. Delete the personal API key of step 1 in the new instance too: it was copied. Stop PostHog in
   Dokploy. Delete it with its volumes when you are sure: **after that there is no way back.** If Dokploy made the record in
   Cloudflare, read this first:

### The record in Cloudflare

If Dokploy made the DNS record of `analytics.example.com` when the domain was added to PostHog, it may also delete it with that domain,
or with the whole PostHog service. **Then nobody finds your analytics any more, although the new instance runs**, and events of that time are lost.
In the public files of Dokploy 0.31 nothing does that, but we do not know what your version does: it was not tried. So:

- Leave the domain at PostHog as long as you can. A stopped PostHog does no harm: `TRAEFIK_HOST` leads to the new instance without it.
- To free the disk, it is enough to stop PostHog and to delete its volumes. The service and its domain can stay.
- If you do delete the domain or the service, do it at a quiet time, with the page of Cloudflare open and what you wrote down in step 2. Look
  at the record at once. If it is gone, add it again with the same values, and see that `https://analytics.example.com/_ready` answers.
- **Never delete `new.example.com` in Dokploy.** `TRAEFIK_HOST` alone does not connect the new instance to Traefik, its domain does.
- Do not add `analytics.example.com` to the new service while PostHog has it: Dokploy could then change or replace the record.

## What people notice

The numbers and pages that differ are in [differences.md](differences.md), in the order in which they show.

**Visitors of your apps: nothing**, apart from the last three rows. Nothing in your apps has to change.

| What | Why it stays |
|---|---|
| The address and the token | The address moves to the new instance. Tokens are copied as they are, old ones too |
| Who they are | Their id is in their own browser, under the address of your app and the token. Both stay, so nobody becomes a new person. `verify` compares every person |
| The value of each flag, also for a visitor who has got one before | The same calculation. Remembered values are copied too. `verify --old-flags` asks both instances |
| Events during the switch | Both instances run. An SDK that gets no answer keeps its events and sends them again |
| Recordings, surveys, early access | The new instance serves the same files to the SDK |
| A transformation that changed events | *Changes:* it does not run here. Events arrive as they were sent, also with what it had removed. `check` warns |
| Site apps, web experiments without code, product tours | *Stop.* `check` counts them, in the table "What visitors of your apps can notice" |
| Flags in the format of version 2 (rules) | *No answer.* `check` blocks for them. PostHog has this format since December 2026 and it is closed: a self-hosted one makes such flags only if somebody has put three internal names into `PERSISTED_FEATURE_FLAGS` |

**The team**

| What | Notices |
|---|---|
| Sign-in | Everybody once more. The same password, the same authenticator app and backup codes |
| Who has no password, since they used Google, GitHub, SAML or a passkey | Needs a new password once: step 6c. `check` says how many |
| Whose only second factor is a passkey | Needs a new password and an authenticator app: step 6c. Not if the app is set up at PostHog before the last copy |
| Old links and bookmarks | Lead to the page with the same content. Public links and invitations work |
| Pages and menu | Look different |
| Slack | Silent until each channel has the address of an incoming webhook: step 9 |
| Batch exports | Off until somebody has checked them and switched them on: step 9. Here they run for whole hours or days in UTC: an hour or a time zone of their own, a first and a last day do not come along. The list of step 9 names them |
| Flags that switch themselves off, such as after many errors | They stay on. Only older versions of PostHog do that. `check` counts them |
| Destinations without a template here, such as CRMs and ads | Off or missing: step 9 |
| Alerts, reports, webhooks | Come from the new instance after the cutover. Reports have tables and no pictures |
| Countries and cities of new events | Without regions if you use the free file: step 2 |
| Countries, addresses and numbers of visitors without cookies, if PostHog did not know the addresses | More countries than before, from the switch on. [Why](#why-there-can-be-more-countries-than-before) |
| Heatmaps, toolbar, notebooks, data warehouse, workflows, the assistant | Not there |
| Roles, and rights for single dashboards or flags | Not there. `check` blocks if somebody could see more than before |

**Scripts and API keys**

| What | Notices |
|---|---|
| Personal API keys, project keys, keys of server SDKs | Work as before, with the same rights |
| Sending events, by SDK or HTTP | Nothing |
| Queries and the usual addresses of the API | Mostly nothing. What is missing: [rest-api.md](compat/rest-api.md) |
| A key in the address (`?personal_api_key=`) or in the body, `?format=csv` | Is refused. Send the key in the header `Authorization`. For a file, use a query |
| `system.*` and tables of a data warehouse in SQL | An error |
| `posthog-cli` | Works with a key in its settings, not with `login` |
| Receivers of webhooks | The same address and content of your template, from the new instance after the cutover |

### Why there can be more countries than before

PostHog has a proxy of its own, a Caddy, which trusts no other proxy in front. In Dokploy it then takes Traefik for the visitor:
its events have an address like `172.18.0.5` in `$ip`, and no country. This shows the most frequent addresses of the last day:

```bash
docker exec "$OLD-clickhouse-1" clickhouse-client -d posthog -q "SELECT JSONExtractString(properties, '\$ip') AS ip, count() FROM events WHERE timestamp > now() - INTERVAL 1 DAY GROUP BY ip ORDER BY 2 DESC LIMIT 5"
```

If nearly all have one private address (`10.`, `172.16.` to `172.31.`, `192.168.`), it was so. The copy keeps old events as they are, so
countries begin with the switch. The new instance also tells PostHog the address in each copy of an event, so they begin there too. This was read
in the public files of PostHog of December 2026. Yours can be others.

## Going back

| When | What it costs |
|---|---|
| Before decision 2 | Nothing. Delete the new service and its volumes in Dokploy |
| After decision 2, mirror on | No event and no recording. What people have changed here (flags, insights, users) must be repeated in PostHog |
| After the mirror was switched off | The same, and events must be sent back with `./analytics migrate rollback --send-events`. Recordings since then stay here |
| After PostHog was deleted | There is no way back |

After decision 2:

```bash
./analytics migrate rollback --list only-here.tsv
```

It lists what was changed only here, and counts events that PostHog does not have. `only-here.tsv` is in
`/etc/dokploy/compose/$NEW/migration`. Then:

1. In PostHog, at `https://old.example.com`: turn off the users and keys that were turned off here, and
   repeat the changes of flags and the deletions of the list.
2. Stop here what sends messages, and switch it on in PostHog again:

```bash
./analytics migrate rollback --start
```

3. Switch the address back. In the *Environment* of the new service, set `TRAEFIK_HOST=new.example.com` and
   `PUBLIC_URL=https://new.example.com`, and deploy it: from now on PostHog answers. If you have already moved the
   domain in Dokploy (step 9), first give it back to PostHog and deploy that.
4. Keep the new instance and its mirror running, and repeat this until it says that no event is only
   here:

```bash
./analytics migrate rollback
```

Going back is complete only when it counts no events that are set aside on disk either. If it says that they
could not be counted, `DATA_DIR` is not the one of the server.

If you stay with PostHog for good, remove its secrets here too, as in step 10: both logins, `migrate.env`, and the container
of the last command: `docker rm $(docker ps -aq --filter "label=analytics.migrate=$NEW")`.

Coming here again later: [migration.md](migration.md#coming-here-again).

## How long it takes

With the default speed limit of 15 MB in a second. *Measured* are 1, 3 and 6 million events of about 2 KB on
x86, with 2 CPUs and 2 GB for each ClickHouse. **The rest is calculated from that**, and nothing was measured on
ARM. A slow server can need twice as long.

| Events | `copy --events` | `verify --events` |
|---|---|---|
| 1 million | 3 minutes (measured) | 20 seconds |
| 3 million | 9 minutes (measured) | 1 minute |
| 6 million | 20 minutes (measured) | 2 minutes (measured) |
| 10 million | about 35 minutes | about 4 minutes |
| 60 million | about 3½ hours | about 20 minutes |
| N | N ÷ 5000 seconds. Larger events take longer: `to_read` of step 1, and a quarter more, ÷ 15 MB | N ÷ 50,000 seconds |

- Events above 1 MB, mostly prompts of AI: half a second more for each, in the copy and again in `verify`. 2,000 of
  them on one day took 17 minutes each time.
- **The copy gets much slower, even ten times, without saying why:** then the old ClickHouse most likely has no memory
  left. The command waits, asks again and goes on. Nothing is lost, let it run.

- `copy --recordings`: `to_read` of the recordings ÷ 15 MB, about 45 minutes for 40 GB. `verify
  --recordings` takes about as long again. The copy needs up to 512 MB of memory beside the server, and 1 GB of
  free disk in the data folder beyond the recordings. `check` looks at that.
- `check`, `copy` and `verify` without an option: seconds to a few minutes. They depend on the number of
  persons, not of events.
- `cutover --finish`: the copies once more with only what is new, and `verify`. Some minutes.
- The table for web analytics, by itself after `cutover --finish`: 4 minutes for 30 million events (measured),
  so about 8 for 60 million. See [Decision 3](#decision-3-cutover).
- A higher `MIGRATE_COPY_MB_PER_SECOND` in `migrate.env`, such as 30, makes the copy of events faster, at best 2 minutes
  instead of 3.3 for each million, and the old instance slower.

## What stops you

A blocker is something that would be lost, wrong, or allowed to the wrong people. The line itself says
what to do. By the word that it begins with:

| It begins with | What it is about | What to do |
|---|---|---|
| `volumes` | Too little disk | Make room, or enlarge the disk |
| `clickhouse`, `postgres` | The login can write, or the data is spread over several servers | Make the login as in step 3. Data on several servers must be brought onto one first |
| `schema`, `events` | A table or column is missing or has an unknown form, or events are in two tables | Look at the login and the name of the database. If they are right, stop here: this PostHog has a form that the program does not know |
| `persons` | In `check`: persons are in two databases. In `verify`: a person differs | `check`: finish what the line says, or give the second database as `MIGRATE_SOURCE_PERSONS_URL`. `verify`: run `copy` again |
| `access`, `tables` | A rule of PostHog keeps somebody out or asks for an approval, and there is no such rule here | Make that project private in PostHog and list its members. Or accept that they see it |
| `users` | In `copy`: somebody who has deleted their account here is still at the source; delete them there too. Otherwise: two accounts whose addresses differ only in upper and lower case, or a second factor with unusual settings | Change one address in PostHog. Let the person set the factor up again |
| `flags`, `cohorts`, `actions` | A condition that is not known here, so that somebody could get another value. In `verify`: another result here | Change it in PostHog, or accept it if it is not used any more |
| `secrets` | No key opens a secret | Add older keys to `migrate.env`: step 3 |
| `recordings`, `files` | Files that are in no store | Add the store that has them, such as the old `minio`. If there is none they are gone already: accept it |
| `deletes` | Somebody has asked for data to be deleted, and PostHog has not done it yet | Finish or withdraw it in PostHog |
| `products` | A product that is in use and not copied as a whole, such as logs | Keep the old instance for it, or accept the loss |
| `insight numbers` | `verify`: an insight has other numbers | Run `copy --events` and `verify` again. If it stays, compare the insight in both instances before you accept it |
| `events`, `recordings` in `verify` | Missing or different here | Run the same `copy` again, then `verify` |
| Anything that is `not as they were copied` | Somebody has changed it here | Accept it if that was on purpose |

Other messages:

| Message | What to do |
|---|---|
| `paused, the source is busy`, or `the source was too busy for 15 minutes` | The server is busy or short of memory. Start the command again at night: it goes on where it was. If memory is short, use [small mode](#only-with-5-to-9-gb-small-mode) or enlarge the server |
| `a command of the migration is running` | `./analytics migrate log` shows it |
| `the command needed more than … MB` | Put a higher number behind `MIGRATE_MEMORY_MB=` in `migrate.env`, such as 2560, or add that line. Start the command again: it goes on at the last page that it had saved |
| `` `migrate check` has not run to its end `` | Settings have changed. Run `./analytics migrate check` again |

**Backups during the move:** stop the command, make the backup, and start the command again. Do not
restore a backup while a command runs.
