# Differential tests

Sends the same synthetic traffic to PostHog and to our app, reads both back
through the public API, and compares. Python 3.12, standard library only.

All commands run from the repository root in the distro:
`wsl -d rewrite -e <command>`.

## Without PostHog

Most work needs only the stored answers in `snapshots/`:

    python3 -I tests/differential/diff.py collect --to app.json -o /tmp/app.json.gz
    python3 -I tests/differential/diff.py compare tests/differential/snapshots/seed1-2000.json.gz /tmp/app.json.gz

`app.json` describes our app: `{"base_url", "project_id", "token", "api_key"}`.
The project must be new: the traffic is the same each time, so a second run would
only be deduplicated. Seed, number of events and namespace must be those of the
snapshot (`--seed 1 --events 2000 --ns r~`, the defaults).

Compare only what the app can already do with `--sections events,persons`. The
sections are events, persons, groups, flags, queries, insights, dashboards.

## With PostHog

    bash tools/test/reference/reference run --fresh -- \
      python3 -I tests/differential/diff.py collect --to /home/dev/reference/main.json -o /tmp/posthog.json.gz

`diff.py both --a ... --b ...` sends to both at once. `tests/reference/README.md`
describes the reference itself.

## Does the runner find anything?

    bash tools/test/reference/reference run --fresh -- \
      python3 -I tests/differential/diff.py faults --to /home/dev/reference/main.json

runs once clean, then through `faulty_proxy.py` with each fault: dropped events,
events sent twice under a new uuid, a time moved by an hour, two merges in the
wrong order, a changed property, a wrong flag. Each must give differences, and
the proxy without a fault must give none. The runner checks that the differences
are at exactly the events that the proxy broke.

## Files

| File | |
|---|---|
| `traffic.py` | the generator; also prints the requests as JSON lines |
| `definitions.py` | cohorts, flags, insights and HogQL |
| `collect.py` | sends, waits, reads back |
| `compare.py` | finds and groups differences |
| `accepted.toml` | known differences, each with a reason; changes need a review |
| `test_differential.py` | tests of all this, no server needed |

## How it works

- Ids and times that differ between two correct runs are replaced: person ids by
  the smallest distinct id of the person, uuids by the event's number, times made
  by the server's clock by the seconds after sending.
- Every event has its number `n`. A missing, extra or different row names it.
- A namespace of two characters starts every distinct id, so several runs fit in
  one project. Flags with a percentage depend on the distinct id and are only
  compared when the namespace is the same.
- Up to 20,000 events are compared one by one. Of more, about 50,000 are, and the
  rest by sums per 10,000 events and event name.
- Two copies of a row with the same key are not a difference: PostHog shows a
  retried event twice until ClickHouse merges it. The number is printed.

## What PostHog itself does not do the same twice

Found by comparing it with itself. The traffic avoids the first three.

- Several `$groupidentify` for one group in one batch: a random one wins.
- Two distinct ids of one person that change it at the same time: a random one wins.
- A flag that uses a new cohort: `errorsWhileComputingFlags` for up to 5 minutes,
  while the flag service still has its old list of cohorts.
- `$current_url`, `$pathname`, `$browser` and similar on a person: a change of only
  these is not stored. See `accepted.toml`.
- An event sent twice can be seen twice until ClickHouse merges its parts.
