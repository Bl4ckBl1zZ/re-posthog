# Insights

`POST /api/environments/{team}/query/` takes PostHog's query nodes. The code is in
`crates/query/src/insights`, one file for each kind.

| Kind | Notes |
|---|---|
| `TrendsQuery` | All maths, formulas, breakdowns, comparing. Not: box plots, heat maps of the calendar, converted currencies |
| `FunnelsQuery` | Ordered, strict and unordered; exclusions, optional steps, breakdowns with all attributions, trend, time to convert, comparing |
| `RetentionQuery` | Recurring, first time and first ever; cumulative; custom brackets; minimum occurrences; 24 hour windows; sum and average of a property; one breakdown, or several cohorts |
| `PathsQuery` | Start and end, groupings, path cleaning, HogQL steps, limits of steps and edges |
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
| Retention | `interval` (the row), `breakdown` (a list). `appearances` lists the columns |
| Lifecycle | `day`, `status` |
| Stickiness | `day` (the number of intervals), `series`, `compare` |
| Paths | `pathStartKey`, `pathEndKey` or `pathDropoffKey` in the `pathsFilter` |

## Differences from PostHog

- Data warehouse series, `samplingFactor` and paths of funnels do not work. Sampling is
  ignored, the others are errors.
- `matched_recordings` is always empty.
- Persons of stickiness are those of one series, not of all.
- Of events of one person at the same microsecond, paths take them by name.

## Speed

`tools/test/insight-speed` fills a ClickHouse that has the limits of the real one with 90
million events, and measures all insights over 7, 30 and 180 days.
