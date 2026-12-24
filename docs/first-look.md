# Try a backup and a restore on the new server

**Tried on 2026-12-24 with `6515b2ad`:** all commands of this page, on an x86 server, with the containers started as Dokploy
does it. **Not tried:** on ARM, and the clicks in Dokploy, such as deleting the service.

Optional, about 10 minutes. It shows on your own server, with its own processor, that a backup of this app brings
everything back. You make 100 events, back them up, make 100 more, and restore: then there must be 100 again.

**Only for a new installation in Dokploy that has nothing you need.** The restore puts all its data back to the moment of
the backup. For the [move](move-runbook.md), the installation must be one where nobody has signed up. So this one is only for
trying: delete it at the end, as in step 5.

**What it touches:** only the containers and volumes of this installation, and its backup folder. PostHog, Dokploy and other
services are not used. The app does not answer for some seconds, during the restore. **Stop at the first error, and ask with
what it says.**

## 1. Prepare
Install as in [install.md](install.md#dokploy), but with `BACKUP_DIR=/var/backups/first-look`, a folder that nothing else uses. It
must not exist before. Open the address, and create the first account. Then open a terminal of the server
as root, and use it for all steps. Replace `analytics-abc123` by the *App Name* of **this** service, not of PostHog:

```bash
NEW=analytics-abc123
URL=https://new.example.com
cd "/etc/dokploy/compose/$NEW/code/deploy" && ./analytics status
```

It must list three services, `app`, `postgres` and `clickhouse`, all `healthy`, and say `ready`. Then:

```bash
TOKEN=$(docker exec "$NEW-postgres-1" psql -U analytics -d analytics -Atc 'SELECT api_token FROM teams ORDER BY id LIMIT 1')
counts() {
  docker exec "$NEW-clickhouse-1" sh -c 'exec clickhouse-client -u "$CLICKHOUSE_USER" --password "$CLICKHOUSE_PASSWORD" -d analytics -q "SELECT '\''events:'\'', count(), '\''different:'\'', uniqExact(uuid) FROM events FINAL WHERE event = '\''restore test'\''"'
  docker exec "$NEW-postgres-1" psql -U analytics -d analytics -At -F ' ' -c "SELECT 'accounts:', count(*) FROM users"
}
look() { for i in $(seq 60); do if counts | grep -q "^events:[[:space:]]*$1[[:space:]]"; then break; fi; sleep 2; done; counts; }
send() {
  for i in $(seq 100); do echo "{\"event\":\"restore test\",\"distinct_id\":\"test-$i\",\"uuid\":\"$(cat /proc/sys/kernel/random/uuid)\"}"; done |
    paste -sd, | sed "s/.*/{\"api_key\":\"$TOKEN\",\"batch\":[&]}/" |
    curl -sS -H 'content-type: application/json' --data-binary @- -w ' (%{http_code})\n' "$URL/batch/"
}
echo "$TOKEN"; counts
```

The first line must begin with `phc_`. Then: `events: 0 different: 0`, and `accounts: 1`.

Events are stored a moment after they are accepted. `look 100` below waits until there are 100, for 2 minutes or a little more, and then
shows the numbers. If they are not the ones on this page after that, stop and ask.

## 2. Events and a backup

```bash
send; look 100
```

`send` must end with `(200)`, and then it must say `events: 100 different: 100` and `accounts: 1`.

```bash
./analytics backup && ./analytics backups
BACKUP=$(./analytics backups | tail -1 | cut -d' ' -f1); echo "$BACKUP"
./analytics verify "$BACKUP"
```

The last line of `backups` is the new one, with its date and size.

## 3. Something new, and the restore

```bash
send; look 200
```

Now it says `events: 200 different: 200`. Then:

```bash
./analytics restore "$BACKUP"
```

It asks before it changes anything: type `yes`. It must end with `restored` and the name of the backup, and a line about the data from
before.

## 4. Look

```bash
look 100; ./analytics status
```

- `events: 100 different: 100`: the events of the backup are back, and those from after it are gone, as they should be.
- `accounts: 1`, all services `healthy`, and `ready`.
- The page in the browser still knows you, and *Activity* shows the events.

```bash
send; look 200
```

`events: 200 different: 200` shows that it goes on after the restore. That is all.

## 5. Remove it
First see which folder the backups of this installation are in:

```bash
grep '^BACKUP_DIR=' .env
```

In Dokploy, delete **this** service, and let it delete the volumes too. Look at the name twice: PostHog has a service of its own.
The backups are not in a volume, so they stay. **Only if the line above says exactly `BACKUP_DIR=/var/backups/first-look`**, delete them too:

```bash
rm -r /var/backups/first-look
```

If it is another folder, leave it: backups of another installation can be in there, and the list of its files does not say whose they are.
