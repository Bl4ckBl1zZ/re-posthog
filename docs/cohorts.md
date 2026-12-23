# Cohorts and actions

The code is in `crates/cohorts`, and the pages in `web/src/features/cohorts` and `actions`.
Both belong to a project. The members of a cohort belong to one environment.

## Where members are

| | Dynamic | Static |
|---|---|---|
| Truth | `cohorts.filters`, in PostHog's format | Postgres `static_cohort_members`, moved by merges |
| Queries (`IN COHORT`, filters) | ClickHouse `cohort_members` | the same, as a copy |
| Feature flags | evaluate the criteria themselves | read Postgres |

Feature flags cannot use criteria about events, as in PostHog. The API refuses both ways round.

## Calculation

The job `cohort_calculate` writes the members under a new version, then sets
`cohort_calculations.version`, so all members change at once. If it fails, the old ones stay and
`last_error` says why. It runs one at a time:

- after a change of the cohort, or of a cohort inside it
- after persons were added to or removed from a static cohort
- each hour, the oldest first. If all of them together take more than 15 minutes in an hour, each waits longer
- after a failure 1, 2, 4 ... hours later

It uses one processor and pauses while people query, for 30 seconds at most; then it starts again without
pauses, so that it is always done. Members are only written again if somebody
came or went. `cohort_history` keeps the last 200 calculations of each cohort.

A dynamic cohort inside another one is put in with its criteria, so its own last calculation does not matter.

## Criteria

All of `person`, `person_metadata` (`created_at`), `cohort`, and `behavioral` with `performed_event`,
`_multiple`, `_first_time`, `_sequence`, `_regularly`, `stopped_performing_event` and
`restarted_performing_event`, about events or actions, with `negation` and nested groups.

Different from PostHog:
- Only negative criteria are allowed: "did not buy" is everybody else.
- Persons without a profile are never members.
- The API refuses a number above 1e308 in a criterion. PostHog saves it, and then fails to calculate the cohort.
  One that was copied is kept, and fails here too: it gets no members, and a flag that uses it fails as a whole.
- `restarted_performing_event` looks at `event_filters`; PostHog ignores them there.
- New criteria cannot name a deleted cohort or action. Those that are there already, such as after a move, match
  nobody, as in PostHog, and the cohort shows a warning.

## Static cohorts

Members come from a CSV file, a list of person uuids, or a query with a column `person_id` or `distinct_id`
(under 1,000,000 persons), or the persons of an insight (`ActorsQuery`). "Save as cohort" makes both. A file is up to 20 MB or 1,000,000 rows.
