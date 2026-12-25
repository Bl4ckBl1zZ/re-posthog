# Lane `next/web`: the pages of v0.2.2

Written on 2026-12-24, compiled and tested in the round of v0.2.2. What the round found is at the end.
The shapes of the server are in `next.md`, written on `next/server`. The pages of 35, 9, 60 and 85 need that branch and are not
to be released without it.

## Lines of LEFT.md that are done

| # | What | Where |
|---|---|---|
| 1-shell, 35 | Status, "Expires", "Created by", "Last rolled" and the expiry of keys of a project, also when one is rolled | `settings/keys-pages.tsx`, `key-dialogs.tsx` |
| 1-shell, 39 | Activity log as XLSX. Sending it to a destination stays with the owner | `settings/activity-page.tsx` |
| 2-insights, 95 | Horizontal bars with groups, goal lines and dates; pies with all parts in the order of the query. PostHog does not put small parts together, so neither do we | `sql/charts/FlatBars.tsx`, `PieChart.tsx` |
| 3-dashboards, 17 | One box that shows the text as it will look; Markdown is stored | `dashboards/text-editor-impl.tsx` |
| 4-people-replay, 9 | Recordings by mouse activity, also in filters that were moved from PostHog | `replay/filters.ts`, `chips.tsx` |
| 5-flags-errors, 103 | The switch for autocapture in the configuration of errors | `errors/configuration-page.tsx` |
| 6-logs-ai-rest, 44 | Two flame graphs beside each other | `logs/compare-flames.tsx` |
| 6-logs-ai-rest, 60 | "Order of tools" and "Show what comes before and after" | `ai/tool-order.tsx` |
| 6-logs-ai-rest, 84 | A range of the chart of deliveries by dragging | `destinations/deliveries.tsx` |
| 6-logs-ai-rest, 85 | "Or until" so many events; "Mappings" | `destinations/trigger-options.tsx`, `mappings.tsx` |

Flags and logos are now also in the pickers of filter values, in filter chips, at the names of horizontal bars, in retention tables and in the list of login sessions.
Pictures of charts are saved without those at the bars, as an SVG in a file cannot load them.

## The ten most used pages, compared with PostHog again

Read against the code of PostHog, not side by side in a browser. 23 differences that were not in LEFT.md. Events, the rows of recordings, the tabs of a flag and the
tiles of web analytics were the same.

| # | Page | What differed | Now |
|---|---|---|---|
| 1 | Dashboard | Age and "Refresh" stood in a line below each tile | Age in the info window, "Refresh" at the mouse in the head. After 24 hours the clock warns |
| 2 | Dashboard | The colour of a tile was its left edge | A ribbon in the head |
| 3 | Dashboard | "Own filters" stood below the chart | Own dates, "Tile filters applied" and "Ignores dashboard filters" above the title |
| 4 | Dashboard | A running calculation was told below the chart | Behind the title, with "Stop" |
| 5 | Dashboard | Widgets had a line with a link to their page | The title is the link |
| 6 | Home | Three lists in boxes on top | Greeting and a large box for the search |
| 7 | Home | No ways to begin | "Find out" with five questions, beside pinned dashboards, recents and favourites |
| 8 | All lists | "Created by" was only a name | With a circle of the first letters |
| 9 | Lists | Dates at the left; "Last modified" of flags | At the right where PostHog has them there; "Updated" |
| 10 | Insight | No line between "Computed" and the chart, and no word on days that are left out | Both are there |
| 11 | Insight | "Detailed results" stood inside of its box | A heading above it, with "Export" |
| 12 | Person | Order of the buttons | Delete person, Split IDs, Merge |
| 13 | Person | "Related groups" had no explanation | With an info sign |
| 14 | Persons | The views stood behind the filters | Before them |
| 15 | Person, events | "Reset all filters" in the first row | In the second, at the right |
| 16 | Flag | "Archive" | "Archive feature flag" |
| 17 | Web analytics | All buttons on a phone | Behind "Show filters" |
| 18 | Player | Controls always below | "Float controls over recording" |
| 19 | Player | The choice of the window was missing with one window | There, and off |
| 20 | Flag | No "Create cohort" from the people of a flag | **Not done**: the server cannot do it |
| 21 | Flags | No mark at a flag whose cohort is gone | **Not done**: the server does not say so in the list |
| 22 | Player | Bars beside the recording are not in its colours | **Not done**: it needs a look into the picture of each moment |
| 23 | All lists | No picture of who made something | **Not done**: the server sends pictures only for some people |

## Tests that expect something else, on purpose

- `widgets.test.tsx`: the link of an experiment is its title "Trial", not "Open experiment".
- `keys.test.tsx`: keys of a project have an expiry now.
- `dashboards.test.tsx` and `e2e/dashboards.spec.ts`: the box for text has no preview beside it any more. Home has "Recents".

The home page has a second box for the search, so `dashboards.spec.ts` of the real server types into the window.

## Changes of the API

None by this lane. The shapes of keys, of the order of tools and of "or until" come from `schema.d.ts`. The filters and inputs of a mapping are typed by hand, as the
document only calls them objects.

## What the round found

| Fault | Now |
|---|---|
| A text of a dashboard with line breaks of Windows could not be opened in the new box | Opens, and is stored as it was if nobody changes it |
| Parts of the two flame graphs had a name for screen readers that differed from the text | The same text comes first |
| Date range of an insight on phones: the page could be scrolled 9 pixels to the side after a change to the calendar | The list is as wide as the calendar |
| A big number stood at the left | In the middle and up to 64 pixels high, as in PostHog. One with its days below still begins at the left |
| Insights, alerts and subscriptions had another head than the other pages | The same |
| Tables in a box had square corners at the top | Round |
| Activity on phones: each filter had a line of its own | Range and event share one. "Filter" and the view still have their own |
| Spans: "View trace" was cut off at 1440 pixels | In sight |
