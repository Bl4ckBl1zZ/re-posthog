# Which stored insights work

`fixtures/insights/stored.json` has 2,403 insights in PostHog's stored formats: 1,263 from its
source (tests, stories, templates, mocks, without `ee/`), and 1,140 that set one option of its
schema each. `crates/api/tests/insights/stored.rs` converts, saves, opens and calculates them on the
whole server, and then shows them on a dashboard with a date range and a filter. It checks that
they are saved as the same query, that the filter has an effect, and that an insight either has a
result or a message. It does not compare the numbers with PostHog: `tests/differential` does that.

2,250 work. 153 are refused with a message; `fixtures/insights/stored-refused.json` has each one.

## Refused here, but not in PostHog

About 60. The order is a guess at how often people have them. PostHog's source does not say how
often its users do.

| What | Refused | Instead |
|---|---|---|
| Tables of the data warehouse, as series, in retention, filters or breakdowns | 50 | None. There is no data warehouse |
| More than 100,000 intervals: minutes over a year, seconds over two weeks | 4 | A longer interval. Every hour of ten years works |
| SQL on `query_log`, PostHog's list of its own queries | 2 | None |

## Works, but not as in PostHog

- `samplingFactor` is ignored, so numbers are exact.
- SQL for another database (`connectionId`) runs on the events here. The converter reports it.
- Funnels by several properties work. PostHog refuses them.

## Insights that lose a part in the copy

When the converter cannot read or support a part of an insight, the insight is calculated without it,
and its number can be wrong. Then this is said beside the number: on the page of the insight and that of its SQL, on
dashboards, the home page, shared links, in CSV and PNG files, and in the messages of alerts and
subscriptions (webhooks have `is_incomplete`). The API has `import_loss` with the lost parts; shared
links only say that there are some. The same goes for the filters of a dashboard or tile. It stays
until somebody says on the page of the insight that they have checked it, or saves other filters. Copies keep it.
`migrate check` lists the insights by name with each lost part, and `verify` never counts one as equal.

Of the 1,263 from PostHog's source, 53 lose a part and are refused with a message, nearly all for the data
warehouse. About ten are calculated without the part:

- SQL for another database (`connectionId`)
- a filter without a key, a series without an event, a misspelt `date_range`: PostHog refuses them
- a query format newer than we know (`version` 6, from PostHog's tests)

## Refused in both, or no real insight

About 95: retention by two properties at once or by an element (PostHog shows one empty group), `matchesInsight` without a
data point, insights without a series or with one funnel step, filters by recordings or log entries, exclusions that do not fit the
steps, groups of events joined by AND, formulas with a missing series, SQL with mistakes, SQL on
tables and columns that only exist in PostHog's tests, and variables without a value.

`tools/stored-insights/README.md` says how to make the list again.
