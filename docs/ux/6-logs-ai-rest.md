# UX differences: logs, tracing, AI, data pipelines, revenue, products that are missing

Read from code only on 2026-12-24; nothing was built, run or tested. PostHog is commit 91bf421c3 (2026-12-09). Paths of PostHog are from its root, ours from `web/src/` unless they start with `crates/` or `docs/`.

Things behind PostHog feature flags are left out: on an own server client flags are off (`frontend/src/lib/logic/featureFlagLogic.ts:20-22,64-66`, `posthog/settings/feature_flags.py:13`). If the old server had set some, those would be missing here in addition.

A path without a line number means the whole file or folder was the evidence. "None" in ours means that several search terms found nothing.

## Counts

| Kind | HIGH | MEDIUM | LOW | All |
|---|---|---|---|---|
| MISSING | 5 | 33 | 13 | 51 |
| DIFFERENT FLOW | 5 | 19 | 6 | 30 |
| DIFFERENT DEFAULT | 2 | 0 | 2 | 4 |
| BETTER HERE | 0 | 0 | 5 | 5 |
| All | 12 | 52 | 26 | 90 |

The table of missing products at the end is not counted.

## Logs

### 1. Facet rail beside the logs

- **In PostHog:** A rail at the left lists level, service, environment, host, Kubernetes names and more, each value with its count. One click includes a value, another excludes it. Own attributes can be added as facets, values searched, and the rail hidden; the choice is remembered.
- **Here:** Two dropdowns (levels, without counts; services) and an "Attribute" popover: pick key, operator and value, then add.
- **Kind:** MISSING
- **Noticed by a daily user:** HIGH
- **Effort:** M, mostly frontend; counts for any attribute need the backend (`logs/facet_values/` is only used for the service here)
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/FacetRail/facets.ts:218; products/logs/frontend/components/LogsViewer/FacetRail/LogsFacetRail.tsx; products/logs/frontend/components/LogsViewer/config/logsViewerConfigLogic.ts:211 | Ours: features/logs/logs-page.tsx:215-244; features/logs/filters.tsx:46-79
- **NEW**

### 2. Click on a row opens the log

- **In PostHog:** Click anywhere on the row; the details open in a drawer.
- **Here:** Only the time text is a button. A click on the message does nothing.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** HIGH
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/VirtualizedLogsList/VirtualizedLogsList.tsx:100,131 | Ours: features/logs/logs-page.tsx:119-134
- **NEW**

### 3. Long messages are wrapped

- **In PostHog:** Lines wrap by default. A switch in the view settings turns it off, and the choice is remembered.
- **Here:** Always one cut line per log, no switch. The full text is only in the details.
- **Kind:** DIFFERENT DEFAULT
- **Noticed by a daily user:** HIGH
- **Effort:** S-M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/logsViewerSettingsLogic.ts:49-51; products/logs/frontend/components/VirtualizedLogsList/cells/MessageCell.tsx:13-28 | Ours: features/logs/logs-page.tsx:137-142; components/table.tsx (ROW_HEIGHT)
- **NEW**

### 4. Zoom in time from the chart

- **In PostHog:** Drag over the bars to narrow the time range. Buttons beside the date picker zoom in and out. The chart can be folded away, and that is remembered.
- **Here:** The chart only shows numbers on hover; to zoom, set the range by hand in the date picker.
- **Kind:** MISSING
- **Noticed by a daily user:** HIGH
- **Effort:** S-M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsViewerSparkline/index.tsx:178; frontend/src/lib/components/DateFilter/DateRangePicker/DateRangePickerWithZoom.tsx:38,46 | Ours: features/logs/chart.tsx:337-350; charts/ has no range select
- **NEW**

### 5. See what happened around one log

- **In PostHog:** From the row or the drawer: "View surrounding logs" (same service, one minute before and after), "View all logs at this time", "View trace logs", "View session logs".
- **Here:** Links to trace, session and person only. For the surroundings: note the time, clear the search, set a date range (whole days only) and scroll.
- **Kind:** MISSING
- **Noticed by a daily user:** HIGH
- **Effort:** S-M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogContextSelector/logContextUtils.ts:14,60 | Ours: features/logs/attributes.tsx:155-169
- **NEW**

### 6. "Logs" and "Traces" of a session look at the last hour only

- **In PostHog:** The link carries a time window around the log.
- **Here:** The link carries only the session. The target page uses its default of the last hour, so for an older log it is empty although logs exist.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogContextSelector/logContextUtils.ts:14,60 | Ours: features/logs/attributes.tsx:155-169; features/logs/logs-page.tsx:70-73; features/logs/traces-page.tsx:32-35
- **NEW**

### 7. Keyboard in the log list

- **In PostHog:** j/k or arrows move, Enter opens, Space selects, p formats JSON, r refreshes, h/l scroll, Esc closes; a legend lists them. The search box has the focus on opening.
- **Here:** None in the list (only Ctrl/Cmd+K for the command palette).
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsViewer.tsx:268-310 | Ours: app/shell.tsx:37-46; features/logs/logs-page.tsx
- **NEW**

### 8. Actions on a row without opening it

- **In PostHog:** On hover: details, formatted JSON inline, pin, copy, copy link, context, trace, recording.
- **Here:** None. Every action needs the details first; copy link to a log is not offered as an action.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogRowFAB/LogRowFAB.tsx:120,131 | Ours: features/logs/logs-page.tsx:119-142
- **NEW**

### 9. Pinned rows

- **In PostHog:** Pin logs; they stay above the list while you search on, kept in the browser.
- **Here:** No pins.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/logsViewerLogic.ts:359-361; products/logs/frontend/components/LogsViewer/LogRowFAB/LogRowFAB.tsx:120 | Ours: features/logs/logs-page.tsx (no pin; searched pin, sticky, keep)
- **NEW**

### 10. Refresh button (logs, traces, AI)

- **In PostHog:** A refresh button on all three, and the key r in logs.
- **Here:** No button. Reload the page, or change a filter and change it back.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsViewer.tsx:268-310; products/tracing/frontend/TracingFilterBar.tsx; products/ai_observability/frontend/AIObservabilityScene.tsx | Ours: features/logs/logs-page.tsx:200-250; features/logs/traces-page.tsx; features/ai/ai-page.tsx
- **NEW**

### 11. Actions on an attribute in the details

- **In PostHog:** Per attribute: include, exclude, breakdown of its values, add or remove as column, copy. Person and session values link straight on.
- **Here:** One action: only logs with this value.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend (breakdown of values: M)
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogAttributes.tsx:68,78,88,99 | Ours: features/logs/attributes.tsx:125-131
- **NEW**

### 12. Change a filter that is set

- **In PostHog:** Click the chip and change its operator or value; values of the same key are merged.
- **Here:** Remove the chip and add the filter again. The same key twice becomes two filters that must both fit.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/Filters/ | Ours: features/logs/filters.tsx:50-62; features/logs/logs-page.tsx:108
- **NEW**

### 13. Exact times in the date picker

- **In PostHog:** Type "-30M" or exact start and end with hours, minutes and time zone.
- **Here:** A fixed range is whole days only. A rolling range by minutes is possible, but there are no ready choices for 5, 15 or 30 minutes.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend (shared picker)
- **Evidence:** PostHog: frontend/src/lib/components/DateFilter/DateRangePicker/DateRangePicker.tsx:209-221 | Ours: components/date-range-picker.tsx:105-140; lib/date-range.ts
- **NEW**

### 14. Time zone of the shown times

- **In PostHog:** Choice of zone, UTC by default, remembered.
- **Here:** Always the zone of the project.
- **Kind:** DIFFERENT DEFAULT
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/logsViewerSettingsLogic.ts:41 | Ours: features/logs/logs-page.tsx:119-134
- **NEW**

### 15. Oldest first

- **In PostHog:** Click the header of the time column to turn the order round.
- **Here:** Always newest first. Our API already takes `orderBy: earliest`, the page never sends it.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend only
- **Evidence:** PostHog: products/logs/frontend/components/VirtualizedLogsList/columnDefinitions.tsx:226 | Ours: features/logs/api.ts:28-29; features/logs/logs-page.tsx
- **NEW**

### 16. Columns are remembered

- **In PostHog:** Columns can be dragged, resized, renamed and reset, and are kept in the browser for the next visit. Trace id and span id can be columns, and expressions too.
- **Here:** Attributes only, kept only in the address: opening Logs from the menu starts without them. No order, width or names.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S-M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/config/logsViewerConfigLogic.ts:247-248 | Ours: features/logs/columns.tsx; features/logs/routes.tsx:33
- **NEW (missing expressions: KNOWN)**

### 17. Logs grouped by attributes

- **In PostHog:** Third display "Group" beside Logs and Patterns: group by one or more keys and open a group.
- **Here:** Logs and Patterns only.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend too
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsDisplayBar.tsx:56-82 | Ours: features/logs/logs-page.tsx (view: logs or patterns)
- **NEW**

### 18. Patterns: compare two times

- **In PostHog:** Compare patterns with the time before or last week, with a trend column.
- **Here:** Numbers of the chosen time only.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** M, backend too
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsDisplayBar.tsx:100 | Ours: features/logs/ (patterns view); docs/differences.md:164
- **KNOWN**

### 19. Live tail

- **In PostHog:** New logs come in above what is loaded and are highlighted; it pauses in a hidden tab and is not offered with a fixed range or oldest first.
- **Here:** The list is cleared and starts with the last 60 seconds, the date range is hidden, and up to 1,000 rows are kept (PostHog: 250). "Live" is part of the address, so it survives a reload.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/logsViewerLogic.ts; products/logs/frontend/LogsScene.tsx:99 | Ours: features/logs/use-live-logs.ts; features/logs/logs-page.tsx:86-92,209
- **NEW**

### 20. Saved views

- **In PostHog:** A dialog lists views with filters, author and date. Deleting asks first. An opened view is the title of the page and has its own link.
- **Here:** A popover with names. The bin deletes at once for the whole team, with no question and no undo. No link, no sign which view is open.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViews/SavedViewsModal.tsx; products/logs/frontend/logsSceneLogic.tsx:132 | Ours: features/logs/logs-page.tsx:397-437
- **NEW (views with OR are refused: KNOWN)**

### 21. Recent filters

- **In PostHog:** A history menu brings back filters used before, kept in the browser.
- **Here:** Only Back in the browser.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/Filters/FilterHistoryDropdown.tsx | Ours: features/logs/logs-page.tsx
- **NEW**

### 22. Select some logs to copy or export

- **In PostHog:** Tick rows, also a range with Shift, then copy or export only those.
- **Here:** CSV of everything that fits; no selection.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** M, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsExportMenu.tsx:23 | Ours: features/logs/logs-page.tsx:102-107
- **NEW**

### 23. CSV of logs

- **In PostHog:** Starts an export on the server that you fetch later, and refuses above 10,000 logs.
- **Here:** Downloads at once; above 10,000 it gives the latest 10,000 and says so.
- **Kind:** BETTER HERE
- **Noticed by a daily user:** LOW
- **Effort:** -
- **Evidence:** PostHog: products/logs/backend/presentation/views/api.py:118 | Ours: features/logs/columns.tsx:72-99; features/logs/logs-page.tsx:102-107
- **NEW**

### 24. More rows (logs and traces)

- **In PostHog:** Scrolling to the end loads more.
- **Here:** A "Load more" button each 200 logs.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/VirtualizedLogsList/VirtualizedLogsList.tsx | Ours: features/logs/logs-page.tsx:287-294; features/logs/api.ts:55; components/table.tsx (MoreRowsBar)
- **NEW**

### 25. How many logs fit

- **In PostHog:** The total is shown above the list.
- **Here:** Not shown.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** S
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsDisplayBar.tsx | Ours: features/logs/logs-page.tsx
- **NEW**

### 26. Nothing found

- **In PostHog:** Button "Expand time range" and a link to check the drop rules.
- **Here:** Text only.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/VirtualizedLogsList/VirtualizedLogsList.tsx:386,393 | Ours: features/logs/logs-page.tsx:295-302
- **NEW**

### 27. Tabs in the details of a log

- **In PostHog:** Tabs for attributes, related errors with their number, and the raw log with copy; also AI and comments.
- **Here:** One page with attributes and links. No related errors, no raw view.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, related errors need a query
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogDetailsModal/LogDetailsModal.tsx:163,196,207,218 | Ours: features/logs/attributes.tsx
- **NEW (AI and comments: KNOWN)**

### 28. Link to one log

- **In PostHog:** "Copy link to log" opens the page with that log in view.
- **Here:** The address has `open=<id>`, but the log only opens if it is among the rows loaded. With the default "last hour", a link sent to a colleague shows nothing an hour later.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** M; an absolute range in the link is S, a lookup by id needs the backend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogRowFAB/LogRowFAB.tsx:131 | Ours: features/logs/logs-page.tsx:94-101
- **NEW**

### 29. Alerts on logs

- **In PostHog:** Tab "Alerts" in Logs: list with state, last check and history, on/off, snooze. Create in 4 steps (configure, trigger, notify, review) with a trial on past data, "x of y checks", pause between messages and message when it ends. Filters stay editable as a form.
- **Here:** Button "Alert" on the logs page turns the filters into an SQL insight with an alert and moves you to the Alerts page. The filters can later only be changed as SQL. No trial, snooze or list inside Logs from this flow.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** L, backend too
- **Evidence:** PostHog: products/logs/frontend/LogsScene.tsx:67; products/logs/frontend/components/LogsAlerting/LogsAlertCreateModal.tsx:120; LogsAlertList.tsx:192; scenes/LogsAlertDetailScene/LogsAlertDetailScene.tsx:111 | Ours: features/logs/alert-dialog.tsx; docs/differences.md:141
- **KNOWN**

### 30. SQL inside Logs

- **In PostHog:** Tab "SQL" on the logs page.
- **Here:** The separate SQL page.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/LogsScene.tsx:69 | Ours: features/logs/logs-page.tsx
- **NEW**

### 31. Edit and order drop rules

- **In PostHog:** A rule has an edit page with a preview of the volume it hits, and rules are ordered by dragging.
- **Here:** Add, on/off and delete only. A mistake means deleting and typing again, and since the first fitting rule decides, a new order means deleting all of them.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S-M, frontend; the preview is M
- **Evidence:** PostHog: products/logs/frontend/components/LogsSampling/LogsSamplingRulesSortableTable.tsx; LogsSamplingForm.tsx:109 | Ours: features/logs/sampling-rules.tsx:50-125
- **NEW**

### 32. Metrics made from logs

- **In PostHog:** Rules that count logs into a metric.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** L, backend
- **Evidence:** PostHog: products/logs/frontend (settings of logs) | Ours: docs/differences.md:161
- **KNOWN**

### 33. Full screen

- **In PostHog:** A button shows only the list of logs.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/LogsViewer.tsx | Ours: features/logs/logs-page.tsx
- **NEW**

### 34. Old addresses of logs lose their filters

- **In PostHog:** Bookmarks carry `filterGroup`, `dateRange`, `searchTerm`, `savedView`, `linkToLogId`.
- **Here:** `/logs?…` opens, but those names are unknown and dropped: you see the last hour without filters and without a word about it.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S-M, frontend
- **Evidence:** PostHog: products/logs/frontend/logsSceneLogic.tsx:132 | Ours: features/logs/redirects.ts:3; features/logs/routes.tsx:33-53
- **NEW**

### 35. Search by text

- **In PostHog:** Typing opens a list; you choose "Search log message for …" and it becomes a chip. The same box finds attributes and values.
- **Here:** The list filters while you type, after 0.4 s. Attributes are in a separate popover.
- **Kind:** BETTER HERE
- **Noticed by a daily user:** LOW
- **Effort:** - (one box for both would be M)
- **Evidence:** PostHog: products/logs/frontend/components/LogsViewer/Filters/ | Ours: features/logs/logs-page.tsx:63-68
- **NEW**

### 36. Logs of a person

- **In PostHog:** Tab "Logs" on the page of a person.
- **Here:** No tab and no link, although `/logs?person=` works.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: products/persons/frontend/pages/PersonScene.tsx:467-469 | Ours: features/persons/person-page.tsx:92-115
- **NEW**

### 37. From a recording or an error to its trace

- **In PostHog:** "View traces" in the player, "View trace" on an exception.
- **Here:** Neither. Copy the id by hand and filter in Traces.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: frontend/src/scenes/session-recordings/player/player-meta/useViewTracesMenuItem.tsx; products/error_tracking/frontend/components/ExceptionCard/ExceptionCard.tsx:211 | Ours: features/replay, features/errors (no link to traces found)
- **NEW**

## Tracing

### 38. List of single spans

- **In PostHog:** The list shows spans by default; a switch changes to Traces or Operations. Slow or failing inner calls (a query, a request) are listed directly.
- **Here:** One row per trace, filtered by its first span. An inner span is found only by opening traces. The API already takes `rootSpans: false`; whether it then returns spans singly was not run.
- **Kind:** DIFFERENT DEFAULT
- **Noticed by a daily user:** HIGH
- **Effort:** M, probably frontend mostly
- **Evidence:** PostHog: products/tracing/frontend/tracingFiltersLogic.ts:38; products/tracing/frontend/TracingDisplayBar.tsx:58 | Ours: features/logs/traces-page.tsx:48; features/logs/api.ts:135-143
- **NEW**

### 39. Operations

- **In PostHog:** Table per service and operation: count, rate, errors, p50/p95/p99. A row opens a page with the spread of durations and sample traces to step through.
- **Here:** Nothing alike; SQL by hand.
- **Kind:** MISSING
- **Noticed by a daily user:** HIGH
- **Effort:** L, backend too
- **Evidence:** PostHog: products/tracing/frontend/TracingDisplayBar.tsx:58; products/tracing/frontend/TracingOperationScene.tsx:72 | Ours: features/logs/traces-page.tsx
- **NEW**

### 40. Open a trace and come back

- **In PostHog:** The trace opens in a drawer over the list; closing leaves list, filters and place untouched.
- **Here:** A separate page. Its own "Traces" link goes to the list without filters; only Back in the browser keeps them.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** HIGH
- **Effort:** S for the link; M for a drawer
- **Evidence:** PostHog: products/tracing/frontend/TracingScene.tsx:415 | Ours: features/logs/trace-page.tsx:50-54
- **NEW**

### 41. Keyboard in a trace

- **In PostHog:** j/k next and previous span, arrows fold, Esc closes; buttons to fold and unfold all.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S-M, frontend
- **Evidence:** PostHog: products/tracing/frontend/components/TraceView/TraceViewShortcuts.tsx:25 | Ours: features/logs/trace-page.tsx
- **NEW**

### 42. Details of a span

- **In PostHog:** Tabs for attributes, query, logs, operations and raw. An attribute can become a filter or a column.
- **Here:** One long panel; attributes can only be read.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S for the filter button, M for tabs; frontend
- **Evidence:** PostHog: products/tracing/frontend/components/SpanInspector/SpanInspector.tsx:108,118; products/tracing/frontend/components/VirtualizedSpanList/SpanAttributes.tsx:121 | Ours: features/logs/trace-page.tsx:232-233
- **NEW**

### 43. Call tree of a trace

- **In PostHog:** Switch between waterfall and call tree (same calls added up).
- **Here:** Waterfall only.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend
- **Evidence:** PostHog: products/tracing/frontend/components/TraceView/TraceView.tsx:25 | Ours: features/logs/trace-page.tsx
- **NEW**

### 44. Compare two times

- **In PostHog:** "Compare" beside the list, with the difference per operation.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** L, backend too
- **Evidence:** PostHog: products/tracing/frontend/TracingDisplayBar.tsx:116 | Ours: features/logs/traces-page.tsx
- **NEW**

### 45. Work with the chart of traces

- **In PostHog:** Drag to zoom in time; other chart types show the spread of durations, where an area can be chosen.
- **Here:** A chart to look at.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S for zoom; L for the spread, backend too
- **Evidence:** PostHog: products/tracing/frontend/TracingSparkline.tsx:199; products/tracing/frontend/TracingScene.tsx:317 | Ours: features/logs/traces-page.tsx
- **NEW**

### 46. Columns of the traces list

- **In PostHog:** Choose and resize, also attributes; remembered.
- **Here:** Fixed.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend
- **Evidence:** PostHog: products/tracing/frontend/TracingDisplayBar.tsx:115; products/tracing/frontend/tracingConfigLogic.ts:97-119 | Ours: features/logs/traces-page.tsx
- **NEW**

### 47. Sort traces

- **In PostHog:** Click a header, both directions.
- **Here:** A menu with "Latest" and "Slowest first".
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** LOW
- **Effort:** S
- **Evidence:** PostHog: products/tracing/frontend/components/VirtualizedSpanList/ | Ours: features/logs/traces-page.tsx:118-127
- **NEW**

### 48. Copy id or link from a row

- **In PostHog:** Row menu copies the trace id; the drawer copies the link.
- **Here:** Open the trace, copy the address.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/tracing/frontend/components/VirtualizedSpanList/SpanRowActions.tsx:40; products/tracing/frontend/components/TraceDrawer/TraceDrawer.tsx:143 | Ours: features/logs/traces-page.tsx
- **NEW**

### 49. Old links to a trace open the list

- **In PostHog:** `/tracing?trace=<id>&span=<id>&ts=<time>` opens that trace and span. This is the link people pasted into tickets.
- **Here:** Lands on the list of the last hour; trace and span are dropped silently. Filters are lost too, and `/tracing/operation` is not found.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** HIGH
- **Effort:** S, frontend
- **Evidence:** PostHog: frontend/src/lib/components/ViewTraceButton/traceUrl.ts | Ours: features/logs/redirects.ts:3
- **NEW**

### 50. Find a trace by name

- **In PostHog:** One search box for names and attributes.
- **Here:** Only the "Attribute" popover; no box for names of spans.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S-M
- **Evidence:** PostHog: products/tracing/frontend/TracingFilterBar.tsx:51 | Ours: features/logs/traces-page.tsx
- **NEW**

### 51. Only traces with errors

- **In PostHog:** Add a filter on the status.
- **Here:** One switch "With errors".
- **Kind:** BETTER HERE
- **Noticed by a daily user:** LOW
- **Effort:** -
- **Evidence:** PostHog: products/tracing/frontend/TracingFilterBar.tsx | Ours: features/logs/traces-page.tsx
- **NEW**

## AI observability

### 52. Filters on every tab

- **In PostHog:** Filter by any event or person property, cohort or SQL, next to the date, on all tabs.
- **Here:** No control for filters. Model and user can be set by clicking them in a table; nothing else.
- **Kind:** MISSING
- **Noticed by a daily user:** HIGH
- **Effort:** M, backend too
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityScene.tsx:119 | Ours: features/ai/ai-page.tsx:117-127
- **NEW**

### 53. Open a trace and come back

- **In PostHog:** Opens in a drawer over the list, with previous and next (keys P and N) and "Open full page".
- **Here:** A separate page. Its back link keeps only the tab: date, model, user and search are gone. No next or previous.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** HIGH
- **Effort:** S for the link; M for drawer or next/previous
- **Evidence:** PostHog: products/ai_observability/frontend/redesign/trace/TraceDrawerHost.tsx:45; products/ai_observability/frontend/redesign/trace/TraceDrawerRowsHost.tsx | Ours: features/ai/trace-page.tsx:38-42
- **NEW**

### 54. Default time

- **In PostHog:** Lists start with the last hour, the dashboard with 7 days; the choice is remembered.
- **Here:** 7 days on all tabs, kept only in the address.
- **Kind:** DIFFERENT DEFAULT
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/ai_observability/frontend/aiObservabilitySharedLogic.ts:90-91,380-388 | Ours: features/ai/ai-page.tsx:54-60
- **NEW**

### 55. The overview is a dashboard of yours

- **In PostHog:** "Edit dashboard": add, change and remove tiles, open a tile as insight, set an alert.
- **Here:** A fixed page of 4 charts and a table; nothing can be changed or opened as insight.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** M
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityScene.tsx:137 | Ours: features/ai/ai-page.tsx:161-229
- **NEW**

### 56. Input and output in the traces list

- **In PostHog:** On by default: first input and output of each trace, with tools and errors; can be hidden.
- **Here:** Name, user, models, cost, tokens, time. To know what a trace is about, open it.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend too
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityTracesScene.tsx:261; products/ai_observability/frontend/tabs/aiObservabilityTracesTabLogic.ts:121-122 | Ours: features/ai/ai-page.tsx:379-404
- **NEW**

### 57. Search traces by name or id

- **In PostHog:** Behind a flag that is off on own servers.
- **Here:** A search box (needs Enter).
- **Kind:** BETTER HERE
- **Noticed by a daily user:** LOW
- **Effort:** -
- **Evidence:** PostHog: posthog/settings/feature_flags.py:13 | Ours: features/ai/ai-page.tsx:379-391
- **NEW**

### 58. Table of generations

- **In PostHog:** Choose columns (remembered), sort by cost, time or model, open a row inline, export.
- **Here:** Fixed columns, newest first, no export; pages of 100.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend for sorting
- **Evidence:** PostHog: products/ai_observability/frontend/tabs/aiObservabilityGenerationsLogic.ts:301,309 | Ours: features/ai/ai-page.tsx:284-331,406-469
- **NEW**

### 59. Click on an error

- **In PostHog:** Lists all traces with this error; also trend, copy and export.
- **Here:** Opens one example trace. The others cannot be listed. Top 50 only.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend filter
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityErrors.tsx:118,136 | Ours: features/ai/ai-page.tsx:508-529
- **NEW**

### 60. Click on a tool

- **In PostHog:** Shows the generations that call it; also trends, failure rate, combinations and order of tools.
- **Here:** Rows cannot be clicked. Top 50 only.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend too
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityTools.tsx:109 | Ours: features/ai/ai-page.tsx:531-544
- **NEW**

### 61. Sessions of conversations

- **In PostHog:** List beside the conversation with all turns, "Conversation only", and an own address per session.
- **Here:** A row leads to the Traces tab searched by the session; read turn by turn, each on its own page.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend mostly
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilitySessionScene.tsx:250 | Ours: features/ai/ai-page.tsx:471-482
- **NEW**

### 62. Users of AI

- **In PostHog:** All users, columns sortable, first seen, export.
- **Here:** The 100 most expensive; a click filters the traces.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** LOW
- **Effort:** S-M
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityUsers.tsx:14; products/ai_observability/frontend/tabs/aiObservabilityUsersLogic.ts | Ours: features/ai/ai-page.tsx:492-506
- **NEW**

### 63. Read a trace

- **In PostHog:** Views Spans, Thread and Timeline; search inside the trace; j/k between steps; copy and JSON export; Markdown; raw step.
- **Here:** Steps and one panel with plain text. No thread, no search, no keys, no copy or export.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend
- **Evidence:** PostHog: products/ai_observability/frontend/redesign/trace/components/TraceModeTabs.tsx:20; NodeDetail.tsx:86; TraceSearchBox.tsx:71 | Ours: features/ai/trace-page.tsx
- **NEW**

### 64. Evaluations

- **In PostHog:** Own menu entry: judge generations by a model or code, see runs and reports.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** L, backend
- **Evidence:** PostHog: products/ai_observability/frontend/evaluations/ | Ours: docs/differences.md:155
- **KNOWN**

### 65. Playground

- **In PostHog:** Try prompts and models; "Open in Playground" on a generation or prompt.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** L, backend
- **Evidence:** PostHog: products/ai_observability/frontend/playground/ | Ours: docs/differences.md:155
- **KNOWN**

### 66. Clusters

- **In PostHog:** Groups of alike traces.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** L, backend
- **Evidence:** PostHog: products/ai_observability/frontend/clusters/ | Ours: docs/differences.md:155
- **KNOWN**

### 67. Sentiment and human reviews

- **In PostHog:** Tab "Sentiment", and tab "Reviews" with queues and scores.
- **Here:** Neither. Feedback of users has a tab of its own.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** L, backend
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityScene.tsx | Ours: features/ai/ai-page.tsx; docs/differences.md:155 does not name them
- **NEW**

### 68. Prompts in the menu

- **In PostHog:** Entry in the menu.
- **Here:** A button on the AI page, or the command palette.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: frontend/src/products.tsx | Ours: app/nav.ts
- **NEW**

### 69. List of prompts

- **In PostHog:** Search, "show archived" with Restore, text of the prompt, row menu.
- **Here:** No search. An archived prompt cannot be brought back.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** S-M, restore needs the backend
- **Evidence:** PostHog: products/ai_observability/frontend/prompts/LLMPromptsScene.tsx:150,249 | Ours: features/ai/prompts-page.tsx; features/ai/prompt-page.tsx:84-94
- **NEW**

### 70. New version of a prompt

- **In PostHog:** You first read it. "New version", also from an old one, then a review of the changes, then publish. Also duplicate, compare versions, code for Python and Node, and usage.
- **Here:** The editor of the newest version is always open and saves without a review. An old version is read-only with no "use this again". No compare, duplicate or usage; example only for curl.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, frontend mostly
- **Evidence:** PostHog: products/ai_observability/frontend/prompts/LLMPromptScene.tsx:37,146,229; products/ai_observability/frontend/prompts/promptSceneComponents.tsx:85,307,681 | Ours: features/ai/prompt-page.tsx:65-83,99-146,229-240
- **NEW**

### 71. Old addresses of AI pages

- **In PostHog:** Every tab has its address, prompts are at `/prompt-management/prompts`.
- **Here:** Traces, dashboard and prompts by older addresses work. Generations, users, errors, tools, sessions, playground, clusters, evaluations and `/prompt-management/…` are "Page not found". `/ai-observability/traces` opens the overview instead of the traces, and dates and filters are dropped.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: products/ai_observability/frontend/../manifest.tsx; frontend/src/products.tsx | Ours: features/ai/redirects.ts:3-16
- **NEW**

### 72. Keys for tabs

- **In PostHog:** 1 to 5 change the tab.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** S, frontend
- **Evidence:** PostHog: products/ai_observability/frontend/AIObservabilityScene.tsx | Ours: features/ai/ai-page.tsx
- **NEW**

### 73. State of the AI page in the address

- **In PostHog:** Part of it is kept in the browser.
- **Here:** Tab, date, model, user, search and order are all in the address, and there is a tab for feedback and a note on calls without a price.
- **Kind:** BETTER HERE
- **Noticed by a daily user:** LOW
- **Effort:** -
- **Evidence:** PostHog: products/ai_observability/frontend/aiObservabilitySharedLogic.ts | Ours: features/ai/ai-page.tsx:54-60
- **NEW**

## Data pipelines

### 74. Old addresses of destinations

- **In PostHog:** `/data-management/destinations`, `/functions/:id`, `/pipeline/destinations/:id`, `/pipeline/batch-exports/:id`, `/data-pipelines/…`; all older forms are redirected.
- **Here:** All "Page not found": there is no redirects file for destinations, although moved destinations keep their ids. Only `/batch_exports/:id` fits.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** HIGH
- **Effort:** S, frontend
- **Evidence:** PostHog: frontend/src/scenes/scenes.ts:680-752; frontend/src/scenes/urls.ts:71,361-367 | Ours: features/destinations/ has no redirects.ts; features/destinations/routes.tsx:10-36; crates/migrate/src/copy/destinations.rs:416,540
- **NEW**

### 75. Transformations

- **In PostHog:** Change or drop events on arrival from templates, in an order, with a test that shows before and after.
- **Here:** None.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** L, backend
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/; frontend/src/scenes/data-pipelines/ | Ours: docs/differences.md:85
- **KNOWN**

### 76. Rules that drop events on arrival

- **In PostHog:** Editor for conditions with test cases and numbers.
- **Here:** Settings show a copied rule and can only remove it.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M
- **Evidence:** PostHog: frontend/src/products.tsx (/data-management/event-filtering) | Ours: features/settings/filters-page.tsx:24
- **KNOWN**

### 77. Sources, web scripts, managed migrations

- **In PostHog:** Connect outside data, run scripts on your site, start a migration.
- **Here:** None (a move from PostHog has its own command here).
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** L, backend
- **Evidence:** PostHog: frontend/src/scenes/scenes.ts:734-752 | Ours: docs/differences.md:187-203
- **KNOWN**

### 78. Choose a destination

- **In PostHog:** A searchable gallery of dozens of services, batch exports among them.
- **Here:** 9 cards. Batch exports are created from their own tab.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** L; S for each service that only needs an HTTP request
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/list/HogFunctionTemplateList.tsx:58 | Ours: crates/destinations/src/templates.rs:168-273; docs/differences.md:135
- **KNOWN**

### 79. List of destinations

- **In PostHog:** Search, "created by", show paused; a small chart of 7 days that opens the metrics; Pause and Delete in the row menu.
- **Here:** Sortable table without search or row menu: to pause, open it. It shows sent, failed and waiting of the last 24 hours, which PostHog does not.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/list/HogFunctionsList.tsx:226,282,359 | Ours: features/destinations/destinations-page.tsx:67-132
- **NEW**

### 80. Create a destination switched off

- **In PostHog:** The switch is in the form, so it can be saved switched off and tested first.
- **Here:** The form does not say so: a new destination is on at once and starts to send. On/off afterwards is a button that acts at once.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend (API takes `enabled`)
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/configuration/HogFunctionConfiguration.tsx:205 | Ours: crates/destinations/src/http.rs:290-295; features/destinations/destination-page.tsx:149-151,232-242
- **NEW**

### 81. Delete a destination

- **In PostHog:** Gone at once, with "Undo" in the message.
- **Here:** Asks first; no undo.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** LOW
- **Effort:** S-M
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/list/hogFunctionsListLogic.tsx:297-304 | Ours: features/destinations/destination-page.tsx:153,195-196
- **NEW**

### 82. Test a destination

- **In PostHog:** A panel with an event you can edit, "Load new event", real or pretended requests, and the logs of the run. It says if the filters would skip the event.
- **Here:** "Send a test" really sends the newest event that fits, or a made-up one, and shows the answer. The event cannot be chosen, seen first or edited.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend for pretended requests
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/configuration/HogFunctionTest.tsx:264,333 | Ours: features/destinations/destination-page.tsx:260-316
- **NEW**

### 83. Metrics of a destination

- **In PostHog:** Tab with charts over time of sent, failed and filtered.
- **Here:** None beyond the numbers of 24 hours.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend too
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/HogFunctionScene.tsx:575 | Ours: features/destinations/destination-page.tsx
- **NEW**

### 84. Past deliveries

- **In PostHog:** Chart to drag, search by id or text, person, several states, any dates; rows open logs and inputs; re-run selected ones or a whole time window.
- **Here:** Filter by one state, 7 days; "Send again" for one or for all failed.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend too
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/invocations/HogInvocations.tsx:471,581 | Ours: features/destinations/deliveries.tsx:82,132
- **NEW**

### 85. Filters of a destination

- **In PostHog:** Conditions per event, "Trigger options" (once per person in a time, for example), an estimate of the volume, and different content per event.
- **Here:** Events plus conditions common to all. Copied conditions per event are kept but cannot be edited. No limit per person, no estimate.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M, backend for the limit
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/filters/HogFunctionFilters.tsx:471-592; frontend/src/scenes/hog-functions/configuration/HogFunctionConfiguration.tsx:236,262 | Ours: features/destinations/filters.tsx:52-61
- **NEW (Hog, SQL and group filters: KNOWN)**

### 86. Duplicate and history of a destination

- **In PostHog:** "Duplicate" in the menu; tab "History" for one and for all; tab "Notifications".
- **Here:** None of them on these pages.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** S-M
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/HogFunctionScene.tsx:498,620; frontend/src/scenes/data-pipelines/DestinationsScene.tsx:53,60 | Ours: features/destinations/destination-page.tsx
- **NEW**

### 87. Batch exports

- **In PostHog:** Also weekly, with time zone; events, persons or sessions; filters by property; retry or cancel a single run; list of backfills with progress; end date; logs and metrics. (The tab is off by default on hobby servers.)
- **Here:** Hourly or daily, events only, names to include or leave out typed by hand without suggestions, days exported again by range. S3 only.
- **Kind:** MISSING
- **Noticed by a daily user:** MEDIUM
- **Effort:** M-L, backend too
- **Evidence:** PostHog: frontend/src/scenes/data-pipelines/batch-exports/BatchExportConfiguration.tsx:142,224,257,391; BatchExportRuns.tsx:394,443; docker-compose.hobby.yml:62 | Ours: features/destinations/export-page.tsx; docs/differences.md:139
- **KNOWN (S3 only), rest NEW**

### 88. Slack

- **In PostHog:** Connect Slack once, then pick a channel from a list.
- **Here:** Make an incoming webhook in Slack and paste its address, one per channel.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** L, backend and a Slack app of your own
- **Evidence:** PostHog: frontend/src/scenes/hog-functions/configuration/HogFunctionConfiguration.tsx | Ours: docs/differences.md:136
- **KNOWN**

## Revenue and products without a counterpart

### 89. Revenue definitions

- **In PostHog:** `/data-management/revenue`: base currency, revenue events, test accounts. This version of PostHog has no revenue dashboard any more.
- **Here:** No page; the address is not found.
- **Kind:** MISSING
- **Noticed by a daily user:** LOW
- **Effort:** M
- **Evidence:** PostHog: products/revenue_analytics/manifest.tsx | Ours: docs/differences.md:187-203
- **KNOWN**

### 90. Old addresses of products that do not exist here

- **In PostHog:** The product opens.
- **Here:** The general "Page not found. The address may be wrong, or you may not have access to it." That is misleading: nothing says that the product does not exist here or what to use instead, although docs/differences.md knows it.
- **Kind:** DIFFERENT FLOW
- **Noticed by a daily user:** MEDIUM
- **Effort:** S, frontend: a page that names the product and the way instead
- **Evidence:** PostHog: frontend/src/products.tsx | Ours: app/root.tsx:66-75; app/routes.tsx:107-119; docs/differences.md:187-203
- **NEW**

### Products in the menu of a self-hosted PostHog without a counterpart

Taken from the entries without a flag in `frontend/src/products.tsx`. Unless stated otherwise, their old address ends at "Page not found". Docs: `docs/differences.md:187-203`.

| Product | Address | What a user wants to do | Noticed | Here instead |
|---|---|---|---|---|
| Heatmaps | `/heatmaps` | See where people click and how far they scroll | MEDIUM | None; clicks per element by SQL |
| Toolbar | `/toolbar` | Open the own site and click elements to make actions | MEDIUM | Actions by selector, typed by hand |
| Notebooks | `/notebooks` | Write an analysis with live charts and recordings | MEDIUM | Text tiles on dashboards |
| Workflows | `/workflows` | Build a series of steps with waits and messages | MEDIUM | Destinations (one event, one message) |
| Broadcasts | `/broadcasts` | Send a message to a group of people | LOW | None |
| Transactional messages | `/transactional` | Templates for messages | LOW | None; e-mail destination |
| PostHog AI | /ai, /max | Ask a question in words | MEDIUM | `/ai/mcp`: connect an assistant of yours. `/ai` is **not** "not found": it opens AI observability here. `/max` is not found |
| Data warehouse sources | `/data-management/sources` | Bring in Stripe, Postgres and others and join them | MEDIUM | SQL on events only |
| Transformations | `/data-management/transformations` | Change events on arrival | MEDIUM | None (entry above) |
| Event ingestion filtering | `/data-management/event-filtering` | Drop events on arrival | LOW | Settings, filters: read and remove copied rules |
| Web scripts | `/web-scripts` | Run a script or banner on the site | LOW | Put it in the site |
| Managed migrations | `/managed_migrations` | Import old events from elsewhere | LOW | The migrate command, for PostHog only |
| Endpoints | `/endpoints` | Publish a query as an API | LOW | Query API with SQL |
| Metrics (alpha) | `/metrics` | Charts of OpenTelemetry metrics | LOW | None; logs and traces only |
| Data catalog | `/data-catalog` | Look up tables and measures | LOW | Table list on the SQL page |
| Business intelligence, worksheets (beta) | menu entry | Build reports from tables | LOW | SQL insights |
| SQL variables | `/data-management/variables` | Manage variables of queries | LOW | Inside the SQL page |
| Support | `/support/tickets` | Answer tickets of users | LOW | None |
| Business knowledge (beta) | `/business-knowledge` | Texts for the support assistant | LOW | None |
| Evaluations, playground, clusters | /ai-evals/evaluations and others | Judge and try models | MEDIUM | None (entries above) |
| Skills | `/skills` | Texts for assistants | LOW | None |
| MCP analytics | `/mcp-analytics` | See the use of an MCP server of yours | LOW | Insights on its events |
| Replay vision | `/replay-vision` | Let AI watch recordings | LOW | None |
| Revenue definitions | `/data-management/revenue` | Set currency and revenue events | LOW | None |
| Health | `/health` | See problems with SDKs and data | LOW | No page of this name |
| Exports | `/exports` | Fetch files exported earlier | LOW | Files download at once |
| Comments and discussions | side panel | Talk about an insight or recording | LOW | Annotations |

"Links" has no menu entry in this version of PostHog, so nobody misses it.

## Checked and the same

- Logs and traces start with the last hour; levels, services and attributes are in the address.
- Patterns, and a click on one to filter by it.
- Limit of 10,000 rows in the CSV.
- Links from a log to its trace, session and person.
- Settings for the attribute names of person and session, time to keep logs, instructions when there is no data.
- AI: tabs for traces, generations, users, errors, tools and sessions; switch for test users; dashboard of 7 days; old links to a trace with `event`.
- Prompts: versions, labels, references to other prompts.
- Destinations: templates, secrets stay hidden and kept, explicit Save, warning about unsaved changes, pause, delete, test.
- Batch exports: export past days again, test of the connection.

## Not settled

- Whether our API returns single spans in a useful way with `rootSpans: false` (the option exists, no answer was looked at).
- Whether the attribute list of our traces offers the name of a span.
- What a click on a user does in PostHog's AI users table.
- Whether our activity page covers changes of destinations.
- Whether the old server had feature flags switched on by `PERSISTED_FEATURE_FLAGS`.

## Not covered

- Inner flows of evaluations, playground, clusters, reviews and of the wizard for sources (ours has none of them).
- PostHog's flagged redesigns, anything under `ee/`, and layouts on phones.
- Nothing was tried in a browser: speed, focus and wording at run time are not judged.
