# Which stored insights work

`fixtures/insights/stored.json` has 2,403 insights in PostHog's stored formats: 1,263 from its
source (tests, stories, templates, mocks, without `ee/`), and 1,140 that set one option of its
schema each. `crates/api/tests/insights/stored.rs` converts, saves, opens and calculates them on the
whole server, and then shows them on a dashboard with a date range and a filter. It checks that
they are saved as the same query, that the filter has an effect, and that an insight either has a
result or a message. It does not compare the numbers with PostHog: `tests/differential` does that.

2,242 work. 161 are refused with a message; `fixtures/insights/stored-refused.json` has each one.

## Refused here, but not in PostHog

About 65. The order is a guess at how often people have them. PostHog's source does not say how
often its users do.

| What | Refused | Instead |
|---|---|---|
| Tables of the data warehouse, as series, in retention, filters or breakdowns | 50 | None. There is no data warehouse |
| Too many intervals, such as minutes over a year or seconds over two weeks | 6 | A longer interval |
| SQL on `query_log`, `logs`, `posthog.trace_spans` | 4 | None under these names |
| `$virt_` properties, such as `$virt_initial_channel_type` | 1 | `$channel_type` of the session |
| `matchesInsight` in a filter | 1 | None |
| Retention by two properties, or by an element | 2 | One property of the event or person |

## Works, but not as in PostHog

- `samplingFactor` is ignored, so numbers are exact.
- SQL for another database (`connectionId`) runs on the events here. The converter reports it.
- When the converter cannot read or support a part of an insight, the insight is calculated
  without that part. The insight page says so until someone saves its query. Dashboards do not.

## Refused in both, or no real insight

About 95: insights without a series or with one funnel step, filters by recordings or log entries, exclusions that do not fit the
steps, groups of events joined by AND, formulas with a missing series, SQL with mistakes, SQL on
tables and columns that only exist in PostHog's tests, and variables without a value.

`tools/stored-insights/README.md` says how to make the list again.
