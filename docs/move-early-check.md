# An early look, long before the move

`migrate check` reads a PostHog and says what would not come over, would be different, or would stop the
move. This page runs it once on the server where PostHog runs under Dokploy, without installing
anything. The move itself is in [move-runbook.md](move-runbook.md), and starts from nothing: nothing of
this page is needed for it.

**What it does to PostHog.** It reads. The only things that are written there are two logins, which the
last step removes. As for any question, the databases also write their own logs: ClickHouse notes each query in
`system.query_log` and deletes that by its own rules. The report stays on the server, in `/root/precheck`. The
program sends nothing anywhere.

| | |
|---|---|
| Runs as | One container, which is removed when it ends. No service, no volume, no open port, no route in Dokploy |
| Uses at most | 512 MB of memory and half a processor, and in ClickHouse one thread and 512 MB for a query |
| Gives way | It pauses while the load of the server is above 1 for each processor or less than 1 GB is free, and gives up after 15 minutes of that |
| Longest query | 120 seconds in ClickHouse, 60 in Postgres. Postgres allows it three connections |
| Takes | 10 seconds were measured with 13,000 events. More events take longer, probably some minutes. No larger check was measured |
| Needs no database of its own | It keeps its results in memory. If it is interrupted, start it again |

Work in **one terminal of the server, as root**. Replace `posthog-abc123` by the *App Name* of PostHog in
Dokploy.

**Stop at the first error, and ask with what it says.** Nothing is broken by stopping: PostHog runs on as before,
and step 6 removes what is there already. Do not change files or settings of PostHog to get past an error.

## 1. Bring the program

Copy the file of the image to the server (`analytics-arm64.tar.gz`, or `amd64`; `uname -m` says `aarch64` for
arm64), and load it. It has no shell, and nothing starts:

```bash
docker load < analytics-arm64.tar.gz
```

First see that it runs on this processor. It opens no connection and writes nothing:

```bash
docker run --rm --network none --read-only --cap-drop ALL analytics:arm64 --version
docker run --rm --network none --read-only --cap-drop ALL analytics:arm64 selftest
```

Go on only if the last line begins with `self test: ok`. Then prepare the rest:

```bash
umask 077
mkdir -p /root/precheck
cd /root/precheck
OLD=posthog-abc123
IMAGE=analytics:arm64
networks() { docker inspect -f '{{range $name, $_ := .NetworkSettings.Networks}}{{println $name}}{{end}}' "$1" | grep . | sort; }
BOTH=$(comm -12 <(networks "$OLD-db-1") <(networks "$OLD-clickhouse-1") | grep -vx bridge)
NETWORK=$(head -1 <<< "$BOTH")
PG_PASSWORD=$(openssl rand -hex 24)
CH_PASSWORD=$(openssl rand -hex 24)
echo "networks with both databases:" $BOTH
```

The last line must name at least one network. The first one is used; in each of them both databases answer by
their names. If there is none, stop.

**Other names.** This page takes it that the user and the database in Postgres and the database in ClickHouse are
all called `posthog`, as in every PostHog that nobody has changed. See them with these commands. An empty answer
means that the usual name is in use:

```bash
docker exec "$OLD-db-1" sh -c 'echo "Postgres user: $POSTGRES_USER, database: $POSTGRES_DB"'
docker exec "$OLD-web-1" sh -c 'echo "ClickHouse database: $CLICKHOUSE_DATABASE"'
```

If one has another name, use it in steps 2, 3 and 6: behind `-U` (user) and `-d` (database), at the end of
`MIGRATE_SOURCE_POSTGRES_URL`, and for ClickHouse in `GRANT SELECT ON posthog.*` and in one more line of the
settings, `MIGRATE_SOURCE_CLICKHOUSE_DATABASE=<name>`.

## 2. Two logins that can only read

They have only the right to read, and both servers also refuse writing for them. The one for Postgres ends by
itself after two days.

```bash
docker exec -i "$OLD-db-1" psql -U posthog -d posthog -v ON_ERROR_STOP=1 <<SQL
CREATE ROLE precheck LOGIN PASSWORD '$PG_PASSWORD' CONNECTION LIMIT 3 VALID UNTIL '$(date -u -d '+2 days' +%F)';
ALTER ROLE precheck SET default_transaction_read_only = on;
ALTER ROLE precheck SET statement_timeout = '60s';
GRANT USAGE ON SCHEMA public TO precheck;
GRANT SELECT ON ALL TABLES IN SCHEMA public TO precheck;
SQL
docker exec -i "$OLD-clickhouse-1" clickhouse-client --multiquery <<SQL
CREATE USER precheck IDENTIFIED BY '$CH_PASSWORD' SETTINGS readonly = 2, max_threads = 1 MAX 1,
  max_memory_usage = 536870912 MAX 536870912, max_execution_time = 120 MAX 120;
GRANT SELECT ON posthog.* TO precheck;
GRANT SELECT ON system.* TO precheck;
GRANT SHOW TABLES, SHOW COLUMNS, SHOW ROW POLICIES ON *.* TO precheck;
SQL
```

Postgres answers with `CREATE ROLE`, two times `ALTER ROLE` and two times `GRANT`. ClickHouse says nothing if all is
well. If it says

- `Not enough privileges` (`ACCESS_DENIED`): its user may not create users. In a PostHog that nobody has changed it may.
- `Authentication failed`: its user has got a password.

then **stop and ask**. Do not edit PostHog's `users.xml` for this, and do not go on with a login that can write.

## 3. Settings

```bash
cat > settings <<END
MIGRATE_SOURCE_POSTGRES_URL=postgres://precheck:$PG_PASSWORD@$OLD-db-1:5432/posthog
MIGRATE_SOURCE_CLICKHOUSE_URL=http://$OLD-clickhouse-1:8123
MIGRATE_SOURCE_CLICKHOUSE_USER=precheck
MIGRATE_SOURCE_CLICKHOUSE_PASSWORD=$CH_PASSWORD
MIGRATE_MAX_THREADS=1
MIGRATE_MAX_MEMORY_MB=512
MIGRATE_MIN_FREE_MEMORY_MB=1024
END
```

These two logins are enough. Then two things are not looked at, and the report says so: whether the files of
recordings are all there, and whether the old keys open what PostHog has encrypted (second factors, passwords
of destinations).

**If you want to know that too**, also run this. It gives the program PostHog's own keys, for as long as it
runs. The store has no login that can only read. The program only lists its files and reads a few:

```bash
old() { docker exec "$OLD-web-1" printenv "$1"; }
cat >> settings <<END
MIGRATE_SOURCE_STORE_1_NAME=posthog
MIGRATE_SOURCE_STORE_1_ENDPOINT=http://$OLD-objectstorage-1:19000
MIGRATE_SOURCE_STORE_1_BUCKETS=posthog,posthog-files
MIGRATE_SOURCE_STORE_1_ACCESS_KEY=$(old OBJECT_STORAGE_ACCESS_KEY_ID)
MIGRATE_SOURCE_STORE_1_SECRET_KEY=$(old OBJECT_STORAGE_SECRET_ACCESS_KEY)
MIGRATE_SOURCE_SECRET_KEY=$(old SECRET_KEY)
MIGRATE_SOURCE_ENCRYPTION_SALT_KEYS=$(old ENCRYPTION_SALT_KEYS)
END
```

## 4. Look

```bash
docker run --rm --name precheck --network "$NETWORK" --memory 512m --memory-swap 512m --cpus 0.5 \
  --pids-limit 64 --read-only --tmpfs /tmp:size=16m --cap-drop ALL --security-opt no-new-privileges:true \
  --log-driver none --env-file settings "$IMAGE" migrate check --format json > report.json
```

It writes what it is doing. Ctrl-C stops it at any time. Many warnings are normal, and so are some lines
under `STOP`: each says what can be done. To read the whole report, which has names and ids of your people
and projects in it:

```bash
docker run --rm -i --network none --read-only --cap-drop ALL "$IMAGE" migrate report < report.json > report.txt
head -40 report.txt
```

## 5. What you can show to others

```bash
docker run --rm -i --network none --read-only --cap-drop ALL "$IMAGE" migrate report --counts < report.json > counts.txt
cat counts.txt
```

This has only kinds, numbers, days and versions. It can only contain sentences that stand in the program
itself and the names of PostHog's own tables. Everything else, such as names, addresses, ids, tokens, names
of properties and messages of the databases, is a `…`. Read it before you pass it on.

**An image of 23 December 2026 or older can also show ids that are numbers**, in tables with a column such as `id`,
`environment`, `insight` or `cohort`. It shows no names, addresses or tokens. Take these numbers out if they must not
be seen.

## 6. Remove everything

This also works on its own, in a new terminal, if the server or the program stopped in the middle. Run it
again until the end says that nothing is left. Commands that find nothing to remove say so, and that is fine:

```bash
OLD=posthog-abc123
IMAGE=analytics:arm64
docker rm -f precheck > /dev/null 2>&1
docker exec -i "$OLD-db-1" psql -U posthog -d posthog -c 'DROP OWNED BY precheck; DROP ROLE precheck;'
docker exec "$OLD-clickhouse-1" clickhouse-client -q 'DROP USER IF EXISTS precheck'
rm -f /root/precheck/settings
docker image rm "$IMAGE"
```

**See that both logins are gone.** Each number must be `0`:

```bash
docker exec "$OLD-db-1" psql -U posthog -d posthog -Atc "SELECT 'Postgres logins: ' || count(*) FROM pg_roles WHERE rolname = 'precheck'"
docker exec "$OLD-clickhouse-1" clickhouse-client -q "SELECT 'ClickHouse logins: ' || toString(count()) FROM system.users WHERE name = 'precheck'"
echo "containers: $(docker ps -aq --filter name=^precheck$ | wc -l)"
```

If PostHog itself does not run, start it first: the logins are inside of its databases. The one for Postgres cannot be
used any more after two days, even if it was forgotten.

`report.json`, `report.txt` and `counts.txt` stay in `/root/precheck` until you delete them.
