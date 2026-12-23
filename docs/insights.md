# Insights

`POST /api/environments/{team}/query/` takes PostHog's query nodes. The code is in
`crates/query/src/insights`, one file for each kind.

| Kind | Notes |
|---|---|
| `TrendsQuery` | All maths, formulas, breakdowns, comparing, box plots, heat maps of the week, converted currencies. `CalendarHeatmapQuery` gives the heat map alone |
| `FunnelsQuery` | Ordered, strict and unordered; exclusions, optional steps, breakdowns with all attributions, trend, time to convert, comparing |
| `RetentionQuery` | Recurring, first time and first ever; cumulative; custom brackets; minimum occurrences; 24 hour windows; sum and average of a property; one breakdown, or several cohorts |
| `PathsQuery` | Start and end, groupings, path cleaning, HogQL steps, limits of steps and edges; before, after and between the steps of a funnel |
| `LifecycleQuery` | By hour to year |
| `StickinessQuery` | Cumulative, criteria, `intervalCount`, days of the week, comparing |
| `ActorsQuery` | The persons or groups behind a cell of the ones above |

A funnel is read while it arrives: ClickHouse gives the events of each person as one
row, and `steps.rs` walks through them. So its memory does not grow with the people.

Days and weeks are those of the project: its time zone and its first day of the week.

## Persons behind a number

`{"kind": "ActorsQuery", "select": ["person"], "source": {"kind": "InsightActorsQuery",
"source": <insight>, ...}}` with

| Insight | Fields |
|---|---|
| Trends | `day` (none for totals), `series`, `breakdown`, `compare` |
| Funnels | `funnelStep` (negative: who left before it), `funnelStepBreakdown`; for trends `entrancePeriodStart` and `dropOff` |
| Retention | `interval` (the row), `breakdown` (a list). `appearances` lists the columns |
| Lifecycle | `day`, `status` |
| Stickiness | `day` (the number of intervals), `series`, `compare` |
| Paths | `pathStartKey`, `pathEndKey` or `pathDropoffKey` in the `pathsFilter` |

## Differences from PostHog

- Data warehouse series are an error, and `samplingFactor` is ignored.
- Persons behind paths of a funnel have no `matched_recordings`.
- `matched_recordings` is only there for trends, funnels and paths, but not for funnels
  shown as a trend.
- A `TwoDimensionalHeatmap` of trends has the data of a line, as in PostHog.
- Persons of stickiness are those of one series, not of all.
- Of events of one person at the same microsecond, paths take them by name.

## Speed

`tools/test/insight-speed` fills a ClickHouse that has the limits of the real one with 90
million events, and measures all insights over 7, 30 and 180 days.

## Many at the same time

- ClickHouse runs two queries at a time. The others wait, and people take turns: a
  dashboard with 20 tiles does not hold up the insight of somebody else.
- Equal queries at the same time run once, and all get the answer.
- Results are kept for 3 minutes, and those of more than a week for 15. A result that
  took long is kept for a minute per second, at most an hour. Refresh always runs again.
- All queries of people together have a memory limit (`max_memory_usage_for_user` in
  `deploy/compose.yml`), so that there is always room to store events. A query that needed
  more than was left runs again alone. It fails only if it needs too much by itself.

`tools/test/insight-speed load` measures this: dashboards with 20 tiles for five people,
while events come in.

## Currencies

`convertCurrency(from, to, amount, time)` uses the rates that PostHog has in its code: one
for each day from 2000 to 2024. Later days have the last rate, and a currency without a
rate gives 0. They are in ClickHouse's table `exchange_rates`. PostHog gets newer rates
from a service, which we do not have. For newer ones, add a ClickHouse migration.
