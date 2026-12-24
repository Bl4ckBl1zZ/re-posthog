# Lane `sql`: SQL editor and variables

Branch `ux/sql`, with `origin/filters-as` merged into it. **Nothing here was compiled, type-checked, linted or tested.** It was written
and read only. The first run of the compiler and of the tests is that of the round.

## Entries

10 done, 3 partly, 1 not, and 2 that stay as they are because ours is better.

| Entry | State | What |
|---|---|---|
| 80, tabs in the page | - | "Better here". They stay; "New query" is now in the bar above the text, as in PostHog |
| 81, history | done | "History" of an insight has each saved SQL with the difference and "Restore", which first shows the difference in place of the editor. What you ran stays under "Past runs" at the left |
| 82, run a part | done | Ctrl+Enter runs the statement at the cursor or what is marked, Ctrl+Shift+Enter the innermost `SELECT`. The part that runs lights up |
| 83, tidy up | done | Shift+Alt+F, or right click. It says so and changes nothing where the result might mean something else |
| 84, find, replace, Tab | done | Ctrl+F, Ctrl+H, Tab, many cursors (Ctrl+D, Alt+click). F1 opens the menu of our editor's commands, not the list of all commands of VS Code. Escape and then Tab leaves the editor |
| 85, right click on a table | partly | "Query", copy, insert, and help over a name in the text. "Query" is `SELECT * … LIMIT 100`. Joins and computed columns of your own belong to the data warehouse (94) |
| 86, results beside the chart | done | Tabs "Results" and "Visualization", or both side by side, with an edge that can be dragged |
| 87, copy results | done | CSV, JSON, Excel, Markdown; a right click copies a cell. Also a file for Excel |
| 88, variables | done | Menu with search, values, insert, change, delete, and the page `/data-management/variables` with one page for each |
| 89, filters | done | Always there, warns if they do nothing, and a change runs the query again if it has run before |
| 90, saving | done | Name, result in the dialog, then the page of the insight, or the dashboard it was made for |
| 91, editing a saved one | partly | The editor is ready: `/project/N/sql?insight=<short_id>`. The page of the insight still has its small editor; see "Wanted from others" |
| 92, address | done | Text, insight, tab and filters are behind the `#`, as in PostHog. It replaces the entry in the history of the browser, so "back" leaves the page and does not undo a change |
| 93, links never run, mistakes can be clicked | - | "Better here". Kept |
| 94, views, sources, endpoints | not | A product of its own that waits for the owner. No buttons that lead nowhere |
| 95, looks | partly | New: heat map, scatter, box plot, proportion bar, metric, swapped rows and columns, pinned columns. Missing: see below |

Added on request of `shell`: a saved insight that is open here is among the recent things, has the star at the top, and its folder in the panel at the
right, with "Move to another folder" in the menu of `FolderOf`. `MoveToFolder` is not used by itself, or that would be there twice. PostHog's SQL
editor has none of these; they are where its page of an insight has them, except the star, which it has only in the menu of the folder.
`sql?new=true` opens an empty tab, and `data-management/variables?new=true` the dialog for a new variable. "New variable" on that page still leads to
the page for one, as in PostHog.

Missing of 95: turned labels and borders of axes, form of dates, gaps between bars, row with totals, looks of values and goal lines, value and total
in a pie, an unfinished last point, and the switch for annotations. The settings are kept.

## Compared with PostHog's layout

| Page | Now the same | Still different |
|---|---|---|
| SQL editor | Name and description at the top with the buttons at the right; tree at the left; bar with Run, variables and filters; text; results below; all edges can be dragged | Our tabs above the text. "Past runs" beside the tables. A line below the text with the mistakes. "Save as" offers only an insight |
| Results | Tabs, split view, copy, export, share, row details, status line with time and number of rows | A note about the `LIMIT` |
| Settings of a chart | At the left of the chart, tabs "Series", "Conditional formatting", "Display" | Only settings that are drawn |
| Variables, list and page | Columns, search, pages of 25, insights that use it | - |
| Name of an insight | Edited in place | Saved at once. PostHog waits for "Update insight" |

## Wanted from others

- **insights**: "Edit" of an SQL insight goes to `/project/$teamId/sql` with `search={{ insight: short_id }}`, and the small `SqlEditor` in
  `insight-page.tsx` goes away. That closes 91.
- **insights** (`charts/`): what is missing of 95 needs settings of `PieChart`, `TimeSeriesChart` and `CategoryChart`.
- **parts** and **shell**: this lane uses `SceneHeader` and `ScenePanel` of `ux/parts`, and `app/star.tsx`, `app/folders.tsx` and `app/scene-panel.tsx` of `ux/shell`. **Without both branches `sql-page.tsx`
  does not compile.**

## Changes of the API

Not in PostHog; the web app asks with `request()`, as `openapi.json` and `schema.d.ts` come from the round.

- `GET /api/projects/:id/insights/:id/versions/` (`insight:read`): `{ id, sql, created_at, user }`, the newest first.
- `GET /api/projects/:id/insight_variables/:id/insights/` (`insight_variable:read` and `insight:read`): the insights that use a variable.
- Migration `0058_insight_versions.sql`. The last 200 versions of each insight are kept. An insight from before gets its first one with its next change.

## docs/differences.md

- Table row "SQL insights: no heat map, scatter chart, box plot, bar of shares and number with its change": goes.
- Row "SQL insights: some looks are not drawn": only what is missing of 95 stays. Pinned and swapped columns are drawn now.
- "Charts", point 6 of the list at the top: the sentence "For SQL no heat maps, …: these are shown as tables" goes.
- New: "Back" in the browser does not undo a change of the text. The name of an SQL insight is saved at once.

## What may break at the first compile

- `SceneHeader`, `StarButton`, `useRecent` and `FolderOf`, see above. The tests need the fake server of `features/shell`.
- `sql.test.tsx` and `e2e/sql.spec.ts` are almost all new, for the new names and layout. All pictures of the SQL page change.
- `@base-ui/react`: `context-menu`, a menu without a trigger that opens at the pointer (`editor-menu.tsx`), and a menu inside a popover (`variables.tsx`).
- `exactOptionalPropertyTypes` in `looks-editor.tsx`, `results.tsx` and `address.ts`.
- `address.ts` builds on how the router (1.172.0, read, not run) writes what is behind the `#`: as it is given. When
  the app is opened it writes its own form, which has the same meaning. After an update of the router, open a link to a query with several lines.
- `versions.rs`: the `concat!` with `user_json!`, and the types of its parameters in SQL.
- `insights.rs` is also changed by `ux/insights`: `change()` has the new lines of both.
