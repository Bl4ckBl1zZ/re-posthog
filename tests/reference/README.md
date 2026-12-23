# Reference PostHog

A complete self-hosted PostHog, commit 91bf421c (2026-12-09), for comparisons and
migration rehearsals. It runs in the distro `rewrite` from PostHog's own
`docker-compose.hobby.yml` plus `compose.override.yaml` here.

    wsl -d rewrite -e bash tools/test/reference/reference <command>

| Command | |
|---|---|
| `pull` | download the images, about 10 GB, once |
| `prepare` | make the empty installation, once, about half an hour |
| `run [--set NAME] [--fresh] -- <cmd>` | start, run the command, stop, also when it fails |
| `up [--set NAME] [--fresh]` / `down` | start and keep / stop |
| `run --stage S ...`, and within it `stage S` | only the services of a stage, with less memory |
| `status` | RAM per service |
| `wipe --set NAME` | delete the data of one set |
| `wipe --all` | delete everything, also what `prepare` made |

Prefer `run`: it stops by itself. If its script is killed, a second process stops the
containers some seconds later; only a stop of the whole distro ends both, and then
Docker does not start them again. One reference runs at a time; it holds a
7 GB slot, and stops by itself when Windows has less than 8 GB free. Do not wrap
it in `dev run` or `dev slot`. Do your thinking with it stopped: write a script
that records everything in one go.

Starting takes 1.5 to 3 min, `prepare` about 35 min. All services together use
4.7 GB when idle and up to 6.7 GB under the differential runs; web 2 GB, worker 1.5 GB
and ClickHouse 0.7 GB are the largest. Container limits are peaks per service, so
their sum (about 11 GB) is above the 7 GB that the slot reserves.

A recording of insights needs less. `stages.txt` has three stages, for loading events,
making cohorts and asking, and `small.yaml` has lower limits for them, 9.2 GB in all at
most. `tests/differential/record` goes through the stages and keeps every part, so it can
go on after a stop. Recordings of flags, saved insights or replay need all services.

`tests/reference/session` does a recording, the move of a whole PostHog and the mirror test
in one start, and goes on after a stop. It also writes the tables of the reference, without rows, to `FOLDER/schema`.
The step `flags` keeps what PostHog answers for the flags of every person in `FOLDER/flags.json`. `test_session.sh` checks its order with stand-ins.

`tools/test/reference/on-vm` runs the reference on a rented VM.

`prepare` migrates the databases, signs up, and keeps that empty installation. If
it is interrupted, the next one goes on from there. `--fresh` starts from a copy
of it. A set is one installation's
data, `main` by default, and stays on disk until `wipe`. `dev lane-clean h` deletes
all sets too, also the migration source.

`bash tests/reference/test_stop.sh` tests all ways to stop, without a PostHog.

| Port on 127.0.0.1 | |
|---|---|
| 20700 | PostHog: app, API, capture, flags, recordings |
| 20701 / 20702 / 20703 | its Postgres / ClickHouse HTTP / S3 |

`/home/dev/reference/<set>.json` has the address, project token, personal API key
and login. Everything in it is made up on this machine.

`tests/reference/window` records the snapshots of `--kind full`, of `asked` and of logs in one start.
`tests/reference/after-move` compares what a team sees after a move: the test `whole_move` calls it in its
step `ask` if `AFTER_MOVE` has its path.

## Migration source

    wsl -d rewrite -e bash tools/test/reference/migration-source create --events 20000 --recordings 60
    wsl -d rewrite -e bash tools/test/reference/migration-source run -- python3 -I tests/reference/check_source.py
    wsl -d rewrite -e bash tools/test/reference/migration-source remove

`create` leaves the filled databases on disk with PostHog stopped. The keys for
direct access are in `/home/dev/reference/source.json`, and what the source
answered in `source.expected.json`.

## Limits
- Not started: CDP, Temporal, heatmaps, livestream, image export.
  Errors, AI, logs and traces only run in stages of `stages.txt`, not with `services.txt`.
- One project per installation: PostHog sells more, and we do not work around it.
  Licensed features are off, and no `ee/` source is read.
- `capture`, `flags` and the other Rust and Node images carry no version tag. They
  are pinned to builds of 2026-12-09, some hours older than the main image.
- The images report to nobody (`OPT_OUT_CAPTURE`).

## Licences
Everything is downloaded, nothing is copied into this repository or shipped.

| Image | Licence |
|---|---|
| `posthog/posthog` and its Node and Rust services | MIT, except the `ee/` folder inside the main image, which has PostHog's own licence. We have no licence key, so those features stay off |
| ClickHouse (PostHog's build), ZooKeeper, etcd, SeaweedFS, Caddy | Apache 2.0 |
| Postgres / Redis 7.2 | PostgreSQL / BSD 3-clause |
| Redpanda | Business Source License 1.1: free to use, but not to offer as a Kafka service. **Not open source**; PostHog's compose file uses it |
| GeoLite2 City (a file) | MaxMind's GeoLite terms, from the address PostHog's installer uses |

Images on Docker Hub come from Google's public mirror, because Docker Hub limits
anonymous downloads. The digests are Docker Hub's.

`runbook FOLDER <program>` follows [the runbook of the move](../../docs/move-runbook.md) literally with this PostHog
as the old one, through `deploy/test/move.sh`, and gives each step only the services that it needs. It comes after
`session`. With `REFERENCE_KEEP_FREE_MB=10240` a run stops when Windows has less than that for more than a minute.
Beside the page it checks three things. A failure of these is noted, the move goes on, and the exit code is 1 in the end:
plain `cutover` names logs that nobody has copied; web analytics is `not yet` ready before `cutover --finish` and ready
some minutes after it (`SESSIONS` in the output); and its answers are the same before and after
([web_analytics.py](../differential/web_analytics.py)), with a count of the queries that read the table `sessions`.
