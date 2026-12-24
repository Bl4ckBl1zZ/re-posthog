# Lane `ai`: AI observability, destinations, batch exports

The lane is merged, and v0.2.0 was compiled and tested as a whole. What each run showed is in the report of the round; what is not fully done stands in [LEFT.md](../LEFT.md), and differences that stay in [differences.md](../../differences.md).

## Entries of `6-logs-ai-rest.md`

| Entry | State | What |
|---|---|---|
| 52 filters on every tab | done | Time, properties, persons, cohorts, test users. They stay when the tab changes |
| 53 open a trace and come back | done | In a panel of size `xl`, with the ones before and after it. Also a full page, which leads back to the same tab and search |
| 54 default time | done | One hour for lists, 7 days for the dashboard and feedback |
| 55 the overview is a dashboard of yours | done | "Edit dashboard" makes one for the project, once, with the tag `ai-observability`. Each box can be opened as an insight or added to a dashboard |
| 56 input and output in the list | done | Loaded after the numbers. Can be switched off under "Options" |
| 57 search traces | done | Better here, kept. Searches while somebody types, no Enter needed |
| 58 table of generations | done | |
| 59 click on an error | done | Shows its traces |
| 60 click on a tool | done | Shows its generations, over time, which tools are used together, and what comes before and after it. PostHog draws the order as paths; here it is a table |
| 61 sessions | done | |
| 62 users of AI | done | |
| 63 read a trace | done | Spans, thread, timeline, search, copy, save. Of very long traces, what was said is loaded for the first 300 steps |
| 64 evaluations | not | Whole product, waits for the owner |
| 65 playground | not | Whole product, waits for the owner |
| 66 clusters | not | Needs a model that groups the texts. Its old addresses lead to a page that says so |
| 67 sentiment and human reviews | not | Both need parts of 64. The tab "Feedback" shows what people sent |
| 68 prompts in the menu | done | |
| 69 list of prompts | done | |
| 70 new version of a prompt | done | Review before publishing, compare, restore, duplicate, code for Python, Node and curl, usage |
| 71 old addresses of AI pages | done | The query of an old address is lost, see "Wanted from others" |
| 72 keys for tabs | done | 1 to 5 |
| 73 state in the address | done | Better here, kept |
| 74 old addresses of destinations | done | Also `hog-` and `batch-export-` before an id |
| 75 transformations | not | Whole product, waits for the owner |
| 76 rules that drop events | done | By the lane `settings`, at `data-management/event-filtering` |
| 77 sources, web scripts, migrations | not | Whole product, waits for the owner |
| 78 choose a destination | done | With the kinds that exist, and the S3 export among them |
| 79 list of destinations | done | |
| 80 create one switched off | done | |
| 81 delete a destination | done | At once, with "Undo". The server can bring it back for one hour |
| 82 test a destination | done | With an event that can be changed, and without sending |
| 83 metrics of a destination | partly | Events that the filters or the trigger options left out are not counted |
| 84 past deliveries | partly | Filters, chart, bulk and filtered re-run. A bar is pressed or a range dragged. Inputs and logs of a run are not stored, only its error and facts |
| 85 filters of a destination | done | Conditions per event, trigger options with "Or until" so many events, expected volume, "Mappings" with another content for some events. In PostHog each mapping sends for itself; here the first that fits counts, and an event is sent once |
| 86 duplicate and history | done | |
| 87 batch exports | partly | Weekly, time zone, end, filters, compression, encryption, metrics, retry, cancel, backfills. Only events (no persons or sessions), only S3, no tab "Logs" |
| 88 Slack | not | Needs a Slack app of ours. The address of an incoming webhook stays |
| 89 revenue definitions | partly | Its old addresses say what to do instead. There is no revenue page |
| 90 old addresses of missing products | done | One page, `missing/<product>` |

39 entries: 28 done, 4 partly, 7 not. Of the 7, four wait for the owner (64, 65, 75, 77).

## Asked for by other lanes

- **data**: `destinations/new` takes `?action=<id>` and `?event=<name>`, alone or together, and fills in the form. `?template=<id>` skips the
  choice of the kind. Type `NewSearch` in `features/destinations/routes.tsx`. With a test.
- **shell**: the page of a destination has `useRecent`, `StarButton`, `FolderOf` and `MoveToFolder`. That of a prompt has the first two, as
  prompts are in no folder. That of a batch export has the first two with the type `batch_export`, which `KINDS` does not know yet.
- **parts** (ec14ddfe): the panel of a trace has `size="xl"`. The boxes to search traces, prompts, destinations, exports and invocations use
  `useSearchText`. All but the last are in lists with `useListMemory`; the list of AI now remembers its tab and search too, so the menu opens
  the tab that was open last. Invocations are a tab of one destination and are not remembered. The search in the gallery of kinds, in a trace
  and in choices of events is not in the address, so it stays as it was.
- **mcp** (8e316799): "Connect an assistant" says that the address is enough. It has the address with a copy button, switches for this project,
  read only and all tools, `features=` as a hint, steps for Claude, Claude Code, Cursor, Codex and ChatGPT, a link to "Connected apps", and
  the API key as the second way. The steps are those of `mcp.md`, which nobody has tried in the clients. In commands the address has quotes,
  as a shell reads `?` and `&` itself. The page is only true together with `ux/mcp`: without it there is no signing in, and "Connected
  apps" leads nowhere.

## Pages compared with PostHog

Compared by reading the source of PostHog, not side by side in a browser.

| Page | Still different |
|---|---|
| AI dashboard | Fixed boxes. The one that can be changed is a normal dashboard |
| Traces, generations, users, errors, tools | The order of tools is a table. "Feedback" is a tab of ours |
| Trace | In the panel the tree is beside the step, and above it if somebody makes the panel narrow |
| Prompts, prompt | - |
| New destination | Fewer kinds, own signs instead of logos |
| Destination | The switch acts at once, not with Save. Save and Clear are at the bottom only |
| Invocations | No logs or inputs of a run |
| Batch export | As for the destination. No tab "Logs" |
| Notifications | Destinations that send nothing but events of error tracking |

Clocks: in the one hour a year that comes twice, charts by hour show only one of the two.

## Changes of the API

`web/openapi.json` and `schema.d.ts` were not touched. They have to be made anew in the round.
Migration `postgres/0072_destinations_and_exports.sql` only adds, and widens two checks (interval and state of a run).

- `ai/traces/`, `ai/events/`, `ai/sessions/`: `properties`, `error`, `tool`, `errors`; `session`, `sort` and `ascending` where they make sense
- `GET ai/users/`, `ai/errors/`, `ai/tools/`, `ai/previews/`
- New fields: `tools` of traces, `error` and `tools` of events, `name` and `latency` of sessions, `started_at` of the steps of a trace
- `llm_prompts/`: `all_labels`, filter `created_by`; `GET llm_prompts/archived/`, `POST llm_prompts/name/:name/restore/`
- `destinations`: `masking`, `created_by`, `last_week` (list only)
- `POST destinations/sample`; `POST destinations/test` takes `event` and `pretend`, and answers `is_skipped`, `is_pretended`, `request`
- `POST destinations/:id/duplicate`, `POST destinations/:id/restore`, `GET destinations/:id/metrics`
- `GET destinations/:id/deliveries`: `status` with commas, `date_from`, `date_to`, `person`, `search`, `count`; rows have `distinct_id`
- `POST destinations/:id/deliveries/retry`: `ids` or `filter`
- `batch_exports`: interval `week`, `timezone`, `start_hour`, `start_day`, `ends_at`, `compression`, `encryption`, `kms_key_id`, `filters`,
  `created_by`, `last_week`
- `POST batch_exports/:id/restore`, `GET batch_exports/:id/metrics`, `POST batch_exports/:id/runs/:run/retry` and `/cancel`
- `GET batch_exports/:id/runs`: `status`, `date_from`, `date_to`, `latest`, `backfill`
- `POST batch_exports/:id/runs` answers `id` and `runs`; `GET batch_exports/:id/backfills`, `POST batch_exports/:id/backfills/:id/cancel`

Behaviour that changes: a deleted destination or export keeps its secrets, encrypted as before, for up to one hour, so that it can be brought
back. The clean-up then removes them.
