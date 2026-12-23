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
The address must be on this machine, or be named with `--allow-remote <host>`;
redirects are refused. The project must have no events: the traffic is the same
each time, so the answers could be those of an earlier run. `--shared-project`
allows events of other namespaces. Seed, number of events and namespace must be
those of the snapshot (`--seed 1 --events 2000 --ns r~`, the defaults).

Compare only what the app can already do with `--sections events,persons`, given to
`collect` and to `compare`. The sections are events, persons, groups, flags,
queries, insights, dashboards. A section that is missing and not left out by name is
a failure. So are, also when both sides agree:

- an event, person, group, flag or query without an answer, or an empty answer,
  checked against what `traffic.py` sends,
- an error, wherever it is, also under an accepted path,
- an event that is stored twice, one minute after sending,
- a recording made with another `traffic.py` or `definitions.py`. Then record again.

Two more sections are only there when named, in a snapshot of their own:

    ... collect ... --seed 3 --events 5000 --ns t~ --sections more,zone
    ... compare tests/differential/snapshots/seed3-5000-more.json.gz app.json.gz --sections more --only funnel

`more` has 58 insights: windows, breakdowns with "Other", formulas, percentiles,
sessions, lifecycle, stickiness and others. `zone` asks some of them, and HogQL,
while the project is in New York, where the clocks changed in that time.
`--only` shows the paths with one of these words, so that one area can be tested.

`--kind mixed` sends the traffic of `mixed.py`: merges in the middle, properties of mixed
types, time zones, a change of the clock, an experiment, web analytics. The sections for it
are `wide` (chosen insights), `random` (options by chance, from a fixed seed), `people` (who
is behind a data point), `web` and `experiments`, all in `wide.py`. The project's time zone
and first day of the week change while they are asked. A question that PostHog refuses is
stored as refused, and then not compared.

    COMPARE="--sections random --only trends" SNAPSHOT=seed4-10000-mixed cargo test -p app-tests --test differential -- --ignored --nocapture
    python3 tests/differential/wide.py "utc trends 45"      # shows the question

`sql` asks the queries that PostHog's documentation and templates have (`sql_questions.json`, adapted to
`mixed.py`), in a snapshot of its own. A project that has the traffic already can be asked without sending
it again:

    python3 -I tests/differential/sql_questions.py --to FILE -o sql.json.gz --parts FOLDER

It compares rows, the names of columns, types and the number of rows. Floats may differ by 1 in 10^11,
and JSON text may have its keys in another order: the last line says in how many questions.
`sql_questions_next.json` has questions that came after it: changing `sql_questions.json` makes that
recording useless. They are in the section `asked`.

`--kind full` sends the traffic of `full.py`: calls of AI models, exceptions, bots, recordings. The sections
for it, in `pages.py`, ask what these pages show: `ai`, `errors`, `bots`, `replays`, and `logs`
(`logs_section.py`), which has a snapshot of its own because its times count from now. `asked` has questions
to the traffic of `mixed.py` that came later: `g2_questions.json` and `sql_questions_next.json`. In these
sections a column of SQL without a name may be called differently.

    SNAPSHOT=seed5-6000-full cargo test -p app-tests --test differential -- --ignored --nocapture

`dashboards.py OLD NEW` opens every dashboard at the old and the new server after a move and compares
its tiles.

After a change to `traffic.py` or `definitions.py` the snapshots must be recorded
again with the real PostHog.

## With PostHog

    bash tools/test/reference/reference run --fresh -- \
      python3 -I tests/differential/diff.py collect --to /home/dev/reference/main.json -o /tmp/posthog.json.gz

For the sections of `wide.py`, with less memory and in parts that a stop does not lose:

    bash tools/test/reference/reference run --set four --fresh --stage load -- \
      bash tests/differential/record /home/dev/reference/parts /tmp/seed4.json.gz \
      --kind mixed --seed 4 --events 10000 --ns u~ --sections events,persons,groups,wide,random,people,web

After a stop, the same without `--fresh`, and `--stage` with the first stage that has no
`.done` in that folder. If that is `load`, empty the folder and keep `--fresh`.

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
| `sql_questions.py`, `.json` | the section `sql` |
| `full.py`, `pages.py`, `logs_section.py` | traffic and questions of the pages for AI, errors, bots, recordings, logs |
| `dashboards.py` | every dashboard at two servers |
| `collect.py` | sends, waits, reads back |
| `check.py` | is one recording complete, compared with what was sent |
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
- PostHog shows a retried event twice until ClickHouse merges its parts. For the
  reference the runner asks ClickHouse to merge at once. Our app gets no such help
  and must reach 0 by itself.

## What it does not show, on purpose

- Whole numbers and floats with the same value: JSON does not tell them apart.
- Times below a millisecond, and how a time zone is written.
- Properties as JSON text or as an object, in answers to HogQL.
- Floats that differ by less than 1 in 10^11: sums depend on the order of rows.
- Up to 5 s between two clocks, only for the three times that the server makes.
- `$ip` when the sender gave none: any address counts as "address of the sender".
- The order of paths: PostHog orders equal values at random.
- Links, ids and the wording of a flag's reason (its code and condition are compared).
- Flags with a percentage, when the namespaces differ. A note says so.
- Of runs above 20,000 events, single events that are not in the sample. Their
  sums are compared.

## What PostHog itself does not do the same twice

Found by comparing it with itself. The traffic avoids the first three.

- Several `$groupidentify` for one group in one batch: a random one wins.
- Two distinct ids of one person that change it at the same time: a random one wins.
- A flag that uses a new cohort: `errorsWhileComputingFlags` for up to 5 minutes,
  while the flag service still has its old list of cohorts.
- `$current_url`, `$pathname`, `$browser` and similar on a person: a change of only
  these is not stored. See `accepted.toml`.
- An event sent twice can be seen twice until ClickHouse merges its parts.
