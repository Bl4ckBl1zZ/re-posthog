# Lane `insights`: insights, charts and the list

Branch `ux/insights`. **Nothing here was compiled, type-checked, linted or tested.** It was written and read only. The first run of the
compiler and of the tests is that of the round.

## Entries

"Done" means written, with tests where it has a flow of its own. It does not mean that anybody has seen it run.

| Entry | State | What |
|---|---|---|
| 1, view and edit | done | `/insights/<id>` shows the result, `/edit` the settings beside it |
| 2, after Save | done | Back to the view, or to the dashboard one came from. The arrow has "Save & continue editing", "Save & add to dashboard" and "Save as" |
| 3, first Save | done | One click, with a name made from the query |
| 4, name, description, tags | done | In place in the head, tags in the panel, with Undo |
| 5, duplicate | done | At once, and the copy opens for editing |
| 6, unsaved new insight | done | Kept in the browser: offered on the page of a new one, and as a row on top of the list |
| 7, question before a loss | done | Better here, stays for saved insights. A new one asks nothing, since its draft is kept |
| 8, new one for a dashboard | done | `?dashboard=`; Save puts it there and goes back. The menu on the dashboard is by `dashboards` |
| 9, add to dashboard | done | Button in the head, a list with search, Add and Remove at once, a new dashboard from there |
| 10, filters of a dashboard | done | Better here, stays |
| 11, own addresses | done | `/alerts`, `/subscriptions`, `/sharing`. The windows for the first two are by `web` |
| 12, history in words | done | Says what each part was and is. The server gives the values before and after |
| 13, menu for a new one | done | Cards for each kind and ready forms |
| 14, SQL among the kinds | done | In the menu and in the row of kinds |
| 15, change of the kind | done | Dates, interval, filters, events, breakdown, comparison and shared looks move along; the rest is kept until one comes back |
| 16, first period | done | 7 days for Stickiness and Lifecycle |
| 17, new paths | done | Cleaned and whole addresses |
| 18, first event | done | `$pageview`, else `$screen`, else all events |
| 19 to 28, pickers and filters | by `parts` | Used in the editor. From here: `eventNames` (23) and all sources (24) in the filters of the whole insight, readable names (19) in legends and tables |
| 29, action from an event | done | "Save as action" and "Split events" below the series |
| 30, test users | done | Remembered during the visit, a gear, locked without rules |
| 31, chips | done | `FilterBar` of `parts`, also in retention |
| 32, "Refresh values" | done | By `parts`, in the list of values |
| 33, more breakdowns | done | Session, SQL, elements, flags |
| 34, settings of a breakdown | done | Bins, normalised and cleaned paths, "Other" |
| 35, more values | done | A line below the chart that raises the limit |
| 36, interval by the dates | done | Follows them until one is chosen; can be unpinned |
| 37, time and exact ranges | done | Two months, a time, "Exact time range" |
| 38, running period | done | Also single days of the week |
| 39, which dates | done | Shown in the menu of dates and of the comparison |
| 40, own comparison | done | A number of days, weeks, months and so on earlier |
| 41, formulas | done | "Formula mode", counts on leaving the field, cleans what was typed |
| 42, smoothing | done | 24 hours, 5 minutes |
| 43, impossible intervals | done | Grey, with the reason |
| 44, table of results | done | All dates, total, average or median, share, change; sorting, pinned columns |
| 45, which are drawn | done | Boxes in the table, saved with the insight |
| 46, table of a funnel | done | With people behind the numbers and boxes for values |
| 47, options | done | "Options (n)" above the chart; parts fold; the width can be dragged and is remembered |
| 48, curves and legend | done | Curves, no legend unless asked for |
| 49, more looks | done | Lifecycle, stickiness, pie |
| 50, annotation on the chart | done | Read, add and edit below a period. The window is by `dashboards` |
| 51, only one with Shift | done | Better here, stays |
| 52, people: search | done | A window with search and selects for series, day, value and step |
| 53, people: recordings | done | Those of the event, at its second. The window is by `replay` |
| 54, people: more | done | Rows open to the properties, number of events, id to copy |
| 55, people: go on | done | "View events", "Open as new insight" |
| 56, people of a formula | done | If it has one series |
| 57, groups | done | CSV. No cohort, as in PostHog |
| 58, menu of a path step | done | Start, end, exclude, funnel, copy. The first three only while editing |
| 59, went on, stopped | done | Both with their people |
| 60, start and end | done | From the real addresses, screens and events, and one's own wildcards |
| 61, people on a way | done | From and to |
| 62, paths of a funnel | done | Menu on each step, in a new browser tab |
| 63, what goes with success | done | Better here, stays |
| 64, grid of retention | done | Who came back in which period |
| 65, Excel | done | Charts and people, made in the browser |
| 66, copy as picture | done | |
| 67, 68, exports and refresh | done | Better here, stay |
| 69, insight as SQL | done | New kind of query on the server |
| 70, source | done | Shown and changed as JSON |
| 71, other project | done | Says so if it names actions or cohorts, which do not exist there |
| 72, cohort | done | In the panel of an SQL insight with persons |
| 73, menu of a row | done | View, edit, rename, duplicate, delete |
| 74, several at once | done | Tags and delete, with Undo |
| 75, filters of the list | done | Kind, tags, people, favourites; also in the address |
| 76, created, last viewed | done | Both sort |
| 77, tabs | done | All, mine, alerts, notifications, history |
| 78, pages | done | 30 each, in the address |
| 79, keys | done | Ctrl+Alt+N, Ctrl+Alt+1 to 7, `e` to edit, save, refresh. The others are by `shell`, where SQL is `s q` and not `s q l` |
| 91, edit an SQL insight | done | Leads to the full editor |
| 95, looks of SQL charts | partly | The charts can draw them: borders of the axes, forms of dates, total row, total of a pie. The SQL page uses them only after [the patch](insights-sql-chart.patch) |

Of entries 1 to 79, 10 belong to `parts`. Of the other 69, all are done, 32 by `parts`. 91 is done, 95 is partly done.

## Compared with PostHog's layout

| Page | The same | Still different |
|---|---|---|
| An insight | Head with name, text and buttons; bar with dates, interval, comparison and options; chart; table below; panel at the right | Star (sidebar) and heart (favourite) are both in the head. "What goes with success" is only here |
| Editor | Kinds on top, settings in cards at the left, chart at the right | - |
| New insight | Menu with cards | Our own small drawings on the cards |
| List | Tabs, filters, columns, row menu, bar for several, pages | The row of a draft stands above the head of the table. Alerts and notifications link to their full pages, which have search and filters |
| People | Window, search and selects on top, rows that open | On an insight made of a list of people, names are plain text, as shared pages have no project |

Compared by reading code only. Fresh eyes on the running app are still needed.

Actions for notebooks, endpoints, metrics and Terraform are not offered: these products do not exist here.

## Wanted from others

- **sql, after merging:** `git apply docs/ux/status/insights-sql-chart.patch`. It changes `features/sql/looks.ts` and `sql-chart.tsx`.
- **logs:** keep the description "Made for an alert on logs." of such insights as it is, since the server finds them by it (`FOR_LOG_ALERT` in
  `crates/product/src/insights.rs`). Somebody who changes the description brings the insight back into the list.
- **shell:** `s q l` for SQL, if it should be exactly as in PostHog. This lane adds no key of its own for it.
- **settings:** the fake server always has empty `test_account_filters`; a second environment with rules would make tests shorter.
- **dashboards:** nothing. `noteSlot`, `onZoom`, `ChartExportsSlot` and `links` of `InsightResult` exist as they are used in `insight-tile.tsx`.
- **web:** `messages-menu.tsx` has no user here any more.

## Changes of the API

- `POST query/`: kind `InsightSqlQuery` gives an insight as SQL
- `GET insights/?hide_log_alerts=true`: without insights made only for an alert on logs. The list of the app asks for it; without it nothing changes
- `activity_log/` of insights: the values before and after a change, and not only the names of fields

No migration. Number 0057 stays free.

## `docs/differences.md`

- Goes: "Charts: no choice of single days of the week", in both places
- Goes: "The choice to leave out test users is not remembered from page to page", for insights. Check the other lists before it is removed
- Goes: "Paths of funnels do not name recordings", if the round shows that the recordings appear there
- Changes: "Other insights: some looks are not drawn". Only the colours of a single number by its direction are left
- Changes: "SQL insights: some looks are not drawn" and "no heat map, scatter chart, ...". Compare with `lost-looks.json` once `sql` is merged and the patch applied

## Likely to break in the round

**Compiler**
- **`crates/product` needs `ux/settings`:** `activity::changes` and `activity::only_name` in `crates/core/src/activity.rs` are written there. Alone, this branch
  does not compile, neither the server nor the web app
- Imports of parts that exist only on other branches: `scene`, `tag-editor`, `bulk-bar`, `filter-bar`, `taxonomic-picker`, `lib/labels`, `lib/list-memory`, `lib/search-text`,
  `lib/shortcuts` (`parts`); `star`, `folders` (`shell`); `discussion` (`settings`); `alert-button`, `subscription-button`, `subscription-actions`, `destination-cell`,
  `alert-form`, `status` (`web`); `chart-notes`, `note-dialog` (`dashboards`); `person-card` (`people`); `recording-dialog` (`replay`)
- Optional props under `exactOptionalPropertyTypes`, and `navigate` with a computed address
- `lost-looks.json` is also read by `crates/migrate`; it says that charts of `ux/sql` are drawn, so it is right only with that branch

**Tests**
- Labels of buttons and fields, as most tests look for them. Those of other lanes were read in their branches
- Dragging on charts, menus within windows, and the clipboard in happy-dom
- `stored.test.tsx` uses `renderInProject` of `parts`, since the editor has links now
- `crates/migrate/tests/forgotten.rs` and `lost.rs`, if `ux/sql` is not merged first

**Pictures:** all of insights and charts are different, and have to be taken anew.
