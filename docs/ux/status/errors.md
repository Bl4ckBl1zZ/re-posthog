# Lane `errors`: surveys and error tracking

Branch `ux/errors`. **Nothing here was compiled, type-checked, linted or tested.** It was written and read only. The first run of the
compiler and of the tests is that of the round. The tests were written with the code and have never run either.

## Entries

"All five products" is only about the folders `surveys` and `errors` here.

| Entry | State | What |
|---|---|---|
| 1, page shortcuts | done | Surveys: `mod+n` makes a new one, `mod+f` goes to the search. Issues: `r` loads again |
| 2, way back keeps filters | done | From a survey and from an issue, with the whole search of the list |
| 3, links between products | done | The flag of a survey is a link |
| 71, launch asks | done | The dialog lists who sees it and when. On a draft, a review with things to check comes before it |
| 72, resume asks | done | Stop asks as well |
| 73, archiving a running one | done | "Stop and archive" sets the end, so one that is taken out stays stopped |
| 74, from idea to live | done | Guide with questions, where, when, look and launch. Full editor one click away, remembered |
| 75, templates | done | 15 and a blank one, in own words |
| 76, row menu | done | Launch, stop, resume, copy, archive, delete |
| 77, list filters | done | Mode, status, creator; in the address and remembered |
| 78, filter results | done | Properties, answers, click on a bar, "Count each person once", remembered for each survey |
| 79, person and recording | done | Both on each answer and each response |
| 80, all open answers | done | List that grows, and rows that open. The page shows the latest 500, the CSV file up to 50,000 |
| 81, message for an answer | done | Tab "Notifications" on the survey and on the list |
| 82, history | done | On both |
| 83, settings | done | On and off, and the look of new surveys. Kept in `settings.survey_config.appearance` of the environment |
| 84, when it goes away | done | Goes away after the thanks, stops on an event, filters on properties of events |
| 85, intro, Back, Skip, click | done | All, also in the preview |
| 86, order, pasting, flow, look | done | Drag or buttons, list of choices, picture of the flow, 7 themes |
| 87, variant of the flag | done | At once, before saving |
| 88, translations | - | "Better here", nothing to do |
| 89, summary by AI | not | Belongs to the assistant, a product of its own that waits for the owner |
| 90, menus in the row | done | Status, severity, assignee |
| 91, select all, Shift | done | By the selection of the shared `DataTable` |
| 92, memory of the list | done | Status, order, assignee, severity |
| 93, before the error | partly | Tab "Timeline": pages, own events, steps and other exceptions. **No console logs**: they are only in the files of recordings, not in ClickHouse |
| 94, recording beside the stack | done | Tab "Recording" plays in the issue |
| 95, all recordings | done | "View recordings", and a switch "With recording" |
| 96, link to one exception | done | Exception and tab in the address, also for one that is not on the first page |
| 97, properties | done | Table, search, switch for JSON |
| 98, click a share | done | With "Undo filter", all values, and own properties |
| 99, zoom in the chart | done | Click a bar or drag, and undo |
| 100, person | done | Card of `people` |
| 101, insights tab | done | Exceptions, issues, affected users, crash-free sessions, releases |
| 102, alerts inside | done | Configuration, Alerting; the issue has "New notification" too |
| 103, one place | partly | One tab with a list at the left. The switch for autocapture stays in the settings, with a button that leads there |
| 104, try a rule | done | "Test" counts what fits |
| 105, delete several, drag | done | Both modes; Up and Down stay for the keyboard |
| 106, last spikes | done | Kept from now on: there are none from before the update |
| 107, source maps | done | Filter, order, download, delete several |
| 108, releases | done | Commit, branch, repository; the commit is a link for GitHub, GitLab and Bitbucket |
| 109, open all, hide | done | "Hide from search" is in the address and can be taken back |
| 110, suppress similar | done | Offered after an issue was suppressed |
| 111, "or" | done | All or any |
| 112, nothing in this time | done | Buttons for a longer time and for no filters |
| 113, rename | done | In the title |
| 114, coding agent | done | Prompt to fix and prompt to explain. The stack is marked there as data that is not to be obeyed |
| 115, split and tags | - | "Better here", nothing to do |
| 116, quick filters | done | A row above the list, the same filters as on dashboards |
| 117, tickets, summary, comments | partly | Comments and links to tickets by their address. **No new ticket from here** in Linear or GitHub (no such connections). No summary by AI, see 89 |
| 118, assign to a role | not | There are no roles in this app |

Of 51 entries 44 are done, 3 partly (93, 103, 117), 2 not (89, 118), and 2 needed nothing (88, 115).

Added on request: `useRecent`, `StarButton` and `FolderOf` on a survey; undo after deleting a survey (43 of the frame); "View trace" on an
exception (37 of `logs`). Issues have none of the first three, as PostHog has no folders for them.

## Compared with PostHog's layout

Compared by reading PostHog's code. Nobody has seen our pages in a browser yet.

| Page | The same | Still different |
|---|---|---|
| Surveys, list | Tabs, search at the left, three filters at the right, columns, empty state | - |
| Templates | Featured in two columns, "More templates", blank one below | Own words |
| Guide | Name and steps on top, preview at the right, buttons below; launch offered from "When" | - |
| Full editor | Parts in the same order, preview at the right | Question buttons "up" and "down" stay beside the grip |
| Survey, draft | Review before the launch | Pointing at a part does not mark it in the preview; the preview is the survey alone, not a page around it; no word on where a value comes from |
| Survey, results | Filters, numbers, each question with its chart, SQL, export | CSV only, no Excel. No choice of columns for responses. One click on a bar filters; PostHog needs two for choices. Kept from here: chart "By day" (closed), clicks on links, more operators |
| Survey, panel | Same actions and facts | Sections below each other, not tabs |
| Survey, hosted page | - | The link stands below the title |
| Issues, list | Tabs, filters, quick filters, row, bar for selected ones | - |
| Issue | Two halves with an edge to drag; exceptions at one side, the card with tabs at the other; panel | Tab "Recording" and dialogs are those of this app |
| Insights | Numbers on top, trends, releases | - |
| Configuration | List at the left, same parts and order | Autocapture is a button. History of rules is here in addition |

## Wanted from others

- **`shell`**, `crates/product/src/search.rs`, entity `surveys`: add `AND deleted_at IS NULL`. Otherwise the search finds deleted surveys. Recents, stars and folders
  have to leave out deleted ones too.
- **`flags`**, `crates/flags/src/record.rs`, the list of surveys of a flag: add `AND s.deleted_at IS NULL`.
- **`flags`**, `crates/flags/src/surveys.rs`, the page of an `external_survey`: add `AND s.deleted_at IS NULL`. Without it a deleted one shows as closed and not as missing.
  SDKs never get a deleted one: deleting also ends it.
- **`settings`**: names for the activity "restored" of a survey.
- **`dashboards`**: `QuickFiltersDialog` could take the place it is used in, so that its text fits issues.
- Whoever collects the round: write the new routes into `web/openapi.json` and `schema.d.ts`, and the rows below into `docs/differences.md`.

## Changes of the API

Surveys:
- `DELETE surveys/{id}` keeps the survey and ends it. New: `POST surveys/{id}/restore`. It comes back stopped or as a draft, its flags inactive, with another name if that is taken.
- Results, responses and export take `properties` and `answers`. Responses have `person_id` and `session_id`.
- What SDKs get is unchanged.

Error tracking:
- Rules: `{kind}/test`, `{kind}/bulk_delete`, `updated_at`.
- New: `spike_events`; for an issue its `breakdown` and its `links`.
- `symbol_sets`: `order_by`, `bulk_delete`, search by commit.
- Issues: `exclude`, filters by function, groups with "or". Exceptions: `search`, `uuid`, `with_recording`.

Migrations: `0069_error_spike_events.sql`, `0070_error_links_and_deleted_surveys.sql`. The second makes names of surveys unique only among those that are not deleted.

## Likely to break at first

Compiler:
- Imports from other lanes that are not in this branch: `@/app/folders`, `@/app/star`, `alert-button`, `discussion`, `SceneHeader`, `ScenePanel`, `list-memory`, `search-text`, `shortcuts`,
  the player of `replay`, the person of `people`. This branch cannot be built without them.
- `errors/issue-page.tsx` and `errors/issues-page.tsx` import each other.

Server and queries:
- `migrate` checks columns, and `surveys.deleted_at` is new. `0070` drops `surveys_team_id_name_key`, the name PostgreSQL gives by itself to the unnamed `UNIQUE` of `0015`.
- HogQL: `ILIKE` on properties, `person.properties.email`, names in backticks, `$session_id IN (…)` with `session_replay_events`, `UNION ALL` with a limit around it (timeline),
  `uniqIf` with a tuple (releases), `{filters.dateRange.from}` with all time.
- `getSurveyResponse` and `uniqueSurveySubmissionsFilter` in the SQL that the results show.
- Filters by property on the results of a survey refuse above 50,000 events.
- A survey does not come back if a cohort of its flag is gone.

Pages:
- The search boxes of issues, exceptions and surveys use `useSearchText` of `parts` (`ec14ddfe` or later), so box and address cannot differ any more, and nothing is
  written when a page opens. The box of symbol sets keeps its text only on the page, so it stays as it was.
- "View recordings" uses `<Dialog size="xl" fillHeight>`, also from there.
- `<fieldset disabled>` does not reach the selects of Base UI.
- Drag and drop has no test.

Tests:
- Names and roles that were written from reading: `More`, `Select this row`, `Show details`, items of menus. `<details>` and `matchMedia` in jsdom.

## Rows of `docs/differences.md`

- Goes: "Quick filters are on dashboards only", for errors. For logs, see `logs`.
- Changes: "Issues have no links to tickets elsewhere and no summaries by AI" becomes "Tickets elsewhere are linked by their address, and not made from here; no summaries by AI".
- Stays: no summaries of answers by AI; issues belong to people and not to roles.
- New: "The timeline of an exception has no console messages", because they are only in recordings.
- New: "Results of surveys are exported as CSV, not as Excel".
- New: "The page of a survey shows the latest 500 responses"; the export has up to 50,000.
- New: "Spikes are listed from the update on".
