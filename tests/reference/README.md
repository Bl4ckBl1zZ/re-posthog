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
| `status` | RAM per service |
| `wipe [--set NAME]` | delete the data |

Prefer `run`: it cannot be forgotten. One reference runs at a time; it holds a
7 GB slot, and stops by itself when Windows has less than 8 GB free. Do not wrap
it in `dev run` or `dev slot`.

`prepare` migrates the databases, signs up, and keeps that empty installation. If
it is interrupted, the next one goes on from there. `--fresh` starts from a copy
of it. A set is one installation's
data, `main` by default, and stays on disk until `wipe`.

| Port on 127.0.0.1 | |
|---|---|
| 20700 | PostHog: app, API, capture, flags, recordings |
| 20701 / 20702 / 20703 | its Postgres / ClickHouse HTTP / S3 |

`/home/dev/reference/<set>.json` has the address, project token, personal API key
and login. Everything in it is made up on this machine.

## Migration source

    wsl -d rewrite -e bash tools/test/reference/migration-source create --events 20000 --recordings 60
    wsl -d rewrite -e bash tools/test/reference/migration-source run -- python3 -I tests/reference/check_source.py
    wsl -d rewrite -e bash tools/test/reference/migration-source remove

`create` leaves the filled databases on disk with PostHog stopped. The keys for
direct access are in `/home/dev/reference/source.json`, and what the source
answered in `source.expected.json`.

## Limits
- Not started: CDP, Temporal, error tracking, AI, logs, traces, heatmaps,
  livestream, image export. `services.txt` lists what is.
- One project per installation: PostHog sells more, and we do not work around it.
  Licensed features are off, and no `ee/` source is read.
- `capture`, `flags` and the other Rust and Node images carry no version tag. They
  are pinned to builds of 2026-12-09, some hours older than the main image.
- The images report to nobody (`OPT_OUT_CAPTURE`).
