# Lane `logs`: Logs and Tracing

The lane is merged, and v0.2.0 was compiled and tested as a whole. What each run showed is in the report of the round; what is not fully done stands in [LEFT.md](../LEFT.md), and differences that stay in [differences.md](../../differences.md).

## Entries

| # | Entry | State | |
|---|---|---|---|
| 1 | Facet rail | done | At the left, 240 px, can be resized, closes when pulled together, remembered. Counts, own facets, search; clicks include, leave out, take back |
| 2 | Click on a row | done | Opens the drawer |
| 3 | Wrapping | done | On by default, switch in the view settings, remembered |
| 4 | Zoom from the chart | done | Drag or click; buttons beside the time; the chart folds away, remembered |
| 5 | Around one log | done | Four contexts in a drawer over the page, "Open in Logs" |
| 6 | Links look at the last hour | done | All links carry a time around the log or span |
| 7 | Keys in the list | done | j k arrows, Enter, Space, p, r, h l, Esc, and a legend. The search has the focus on opening |
| 8 | Actions on a row | done | Details, JSON, pin, copy, link, context, trace, recording |
| 9 | Pinned rows | done | Above the list, up to 50, kept in the browser |
| 10 | Refresh | done | Logs and Tracing. That of AI is with lane `ai` |
| 11 | Actions on an attribute | done | Include, exclude, breakdown, column, copy; persons and sessions open |
| 12 | Change a filter | done | Click on the chip; the same key is merged |
| 13 | Exact times | done | Own picker for these pages: short times, typed ones, minutes and seconds |
| 14 | Time zone | done | UTC by default, project or device; remembered |
| 15 | Oldest first | done | Header of the time |
| 16 | Columns are remembered | done | Order, width, name, reset. No SQL expressions: known |
| 17 | Groups | done | Up to three keys, sorted by the server |
| 18 | Patterns: compare | done | Time before or last week; trend, examples |
| 19 | Live tail | done | Above what is loaded, marked, off for fixed times and oldest first. Up to 1,000 rows |
| 20 | Saved views | done | Dialog, asks first, undo, title and link. Views with OR stay refused: known |
| 21 | Recent filters | done | Those used for 3 seconds, the last 10 |
| 22 | Selected logs | done | Shift for a range; copy or CSV |
| 23 | CSV | done | Stays as it was (better here) |
| 24 | More rows | done | By scrolling, 250 logs or 100 spans at once |
| 25 | How many fit | done | |
| 26 | Nothing found | done | Longer time, link to the drop rules |
| 27 | Tabs in the details | done | Details, Raw, Related errors with number (within 12 hours) |
| 28 | Link to one log | done | Found by its id and time, wherever the list is |
| 29 | Alerts on logs | done | List, four steps, trial, a button that takes the filters of the viewer, "x of y", pause, message when it is over (on by default, as in PostHog), quiet hours, snooze, page with form and history. Not for each service by itself |
| 30 | SQL inside Logs | done | Tab with an editor; "Open the SQL editor" for the rest |
| 31 | Drop rules | done | Page for each, volume preview, order by dragging or arrow keys, number of the last 24 hours |
| 32 | Metrics from logs | not | A product of its own (known) |
| 33 | Full screen | done | |
| 34 | Old addresses of logs | done | Filters, view, log, tab. A filter with OR is left out and the page says so |
| 35 | Search by text | done | Stays as it was (better here); attributes keep their own button |
| 36 | Logs of a person | done | The tab "Logs" on the page of a person |
| 37 | From a recording or error to its trace | done | "View traces" of a recording and "View trace" of an exception |
| 38 | Single spans | done | Default; Traces and Operations beside it |
| 39 | Operations | done | Table and page with spread, heatmap and samples |
| 40 | Trace over the list | done | Drawer; the list stays. The page of a trace stays for links |
| 41 | Keys in a trace | done | j k, ← →, Esc; fold and unfold all |
| 42 | Details of a span | done | Attributes, Query, Logs, Operations, Raw; filter and column |
| 43 | Call tree | done | "Flame graph": equal calls added up, as rows with bars |
| 44 | Compare two times | done | Table with changes and states. A row opens two flame graphs beside each other, from three usual traces of each time; the name opens the operation |
| 45 | Chart of traces | done | Zoom, heatmap with an area, duration distribution when sorted by duration |
| 46 | Columns of spans | done | Also attributes; order, width; remembered |
| 47 | Sort traces | done | Header of time and duration, both ways |
| 48 | Copy id or link | done | In each row and in the drawer |
| 49 | Old links to a trace | done | Trace, span, filters, `/tracing/operation` |
| 50 | Find by name | done | Name of a span or id of a trace |
| 51 | Only with errors | done | Button stays (better here), and a filter on the status |

49 done, 1 partly (44), 1 not (32).

## Pages compared, and what still differs

- **Logs**: tabs, search bar, chips, chart, rail, display bar and list are in PostHog's order. Tabs have addresses of their own. The button "Attribute" beside the search is
  ours, as the search box filters texts only. No AI and no comments in the details.
- **Alerts tab and its page**, **Configuration** (settings, then drop rules), **drop rule**: same order. "Sample by level" is ours, else such rules could not be changed. The
  heading of the page of an alert has no diagram of single checks beyond the last day.
- **SQL tab**: editor above, rows below. No charts there.
- **Tracing**, **operation**, **trace**: same order and defaults. The drawer has one more button, "Open full page". The heatmap has no scale beside it.
- Not seen side by side in a browser. Distances and heights are from the code of PostHog.

## Changes of the API

All in `crates/logs`; `openapi.json` and `schema.d.ts` were not touched, `api.ts` uses `request()`.

- New: `POST logs/group_by/`, `POST logs/simulate_alert/`, `POST tracing/spans/operations/`, `POST tracing/spans/latency-heatmap/`.
- `logs/query`: `logId`. Spans: `searchTerm`, also the id of a trace. `tracing/spans/count` with `"rootSpans": false` counts traces by any span.
- `logs/patterns`: `compareDateRange`; answers have `trend`, `baseline_count` and `baseline_total_count`.
- `logs/alert_query`: `periods`, `everyMinutes`, `operator`, `threshold`.
- Drop rules have `dropped_24h`. Migration `0071_logs_rule_drops.sql` adds the table for it.
- Alerts keep the form in `config.logs = {filter, trigger}`, and `config.notify_on_end` of lane `web`. An alert saved without it shows the switch off, as it sends no such message. The server of alerts needs no change.
