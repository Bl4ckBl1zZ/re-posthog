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
- Paths around a funnel of sessions or groups are still paths of persons: they go on from one
  session of the funnel to the next.
- Of events of one person at the same microsecond, paths take them by name.

## Correlation

`FunnelCorrelationQuery` says which events (`funnelCorrelationType: events`) or which properties of people
or groups (`properties`, named in `funnelCorrelationNames`, at most 20) go with coming through a funnel.

- Who entered, when, and who came through is what the funnel itself says, without its breakdown.
- An event counts once for each person who did it after the first step and before the last one, or before
  the time for the funnel was over. Steps are left out.
- Odds ratio: `(s + 1) * (F - f + 1) / ((S - s + 1) * (f + 1))`, with `s` of `S` who came through and `f` of `F`
  who got lost. Less than 25 people, or 2% if that is fewer, are left out. The 50 strongest on each side are shown.
- `FunnelCorrelationActorsQuery` gives the people behind a number, also for a cohort.
- 20 million events of 500,000 people in 180 days, with 2 CPUs: 17 s for events, 6 s for two properties, and
  0.4 GB in ClickHouse.

## Speed

`tools/test/insight-speed` fills a ClickHouse that has the limits of the real one with 90
million events, once, and then measures all insights over 7, 30 and 180 days in parts that can
be repeated: see the first lines of the file.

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

`convertCurrency(from, to, amount, time)` uses one rate for each day from 2000 on. Days after
the last known one have its rate, and a currency without a rate gives 0. The SQL editor and
the page of an insight that converts say up to which day there are rates
(`exchange_rates_until` in `query/schema/`).

- Until 2024 the rates are those that PostHog has in its code (table `exchange_rates`).
- From 2025 on they are ours (`new_exchange_rates`): the euro foreign exchange reference rates
  of the **European Central Bank** for about 30 currencies and those tied to them, and the
  quarterly **Treasury Reporting Rates of Exchange** of the U.S. Treasury for the others. The
  ECB's may be used freely if it is named and changes are said: we divide them by the rate of the
  dollar. The Treasury's are free without restriction. Both are for information, not
  for booking payments.
- PostHog takes newer rates from a paid service, so amounts can differ by a little for the ECB's
  currencies, and by more for those with a rate per quarter. For ETB, LBP, MMK, NGN, SDG, SSP,
  SYP and YER, official and market rates are far apart, and PostHog may use the other one.
  AWG and BTC keep their last rate of 2024.

**Newer rates.** A server never downloads them: they come with a new version.

1. On a computer with internet, run `python3 -I tools/exchange-rates`. It writes
   `migrations/clickhouse/0011_new_exchange_rates.tsv.gz` and `.day`, and prints jumps of over
   25 % to look at.
2. Commit both files and release. At its start, a server loads them if they go further than what
   it has. An older version leaves newer rates alone.
