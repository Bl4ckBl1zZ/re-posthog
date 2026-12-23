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
- each hour, or less often for one that takes longer than 72 seconds (50 times its duration)
- after a failure 1, 2, 4 ... hours later

A dynamic cohort inside another one is put in with its criteria, so its own last calculation does not matter.

## Criteria

All of `person`, `person_metadata` (`created_at`), `cohort`, and `behavioral` with `performed_event`,
`_multiple`, `_first_time`, `_sequence`, `_regularly`, `stopped_performing_event` and
`restarted_performing_event`, about events or actions, with `negation` and nested groups.

Different from PostHog:
- Only negative criteria are allowed: "did not buy" is everybody else.
- Persons without a profile are never members.
- `restarted_performing_event` looks at `event_filters`; PostHog ignores them there.
- A criterion on a deleted cohort or action is an error; PostHog takes it as matching nobody.

## Static cohorts

Members come from a CSV file, a list of person uuids, or a query with a column `person_id` or `distinct_id`
(under 1,000,000 persons), or the persons of an insight (`ActorsQuery`). "Save as cohort" makes both. A file is up to 20 MB or 1,000,000 rows.
