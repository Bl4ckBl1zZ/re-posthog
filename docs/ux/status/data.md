# Lane `data`: cohorts, actions, data management

Branch `ux/data`. **Nothing here was compiled, type-checked, linted or tested.** It was written and read only. The first run of the
compiler and of the tests is that of the round.

## Entries of `4-people-replay.md`

| Entry | State | What |
|---|---|---|
| 76 recordings of a cohort | done | Row menu and panel of the page. Needs the filter by cohort of the replay list |
| 77 filter cohorts, export from the list | done | Type and creator. Export of the important or of all columns, with `columns` of the export of the lane `people` |
| 78 "Calculate now" | done | Better here, kept |
| 79 duplicate with criteria | done | As dynamic or as static |
| 80 people by hand | done | When it is made, and later with "Add users". Who is in it already cannot be chosen. At most 1,000 at once |
| 81 static from criteria | done | "Criteria · One-time snapshot". The criteria stay readable |
| 82 test users | done | Switch above the criteria |
| 83 links in "Used in" | done | Also experiments, which now keep a cohort from being deleted |
| 84 persons of a cohort | done | The table of the lane `people`: columns, order, filters, saved views, export, card of a person |
| 85 remove a person | done | Asks first |
| 86 duplicate a group | done | |
| 87 history of calculations | done | Better here, kept. In the tab "History", with who changed what |
| 88 undo after deleting | done | Actions and cohorts, also "Restore" on their pages. Playlists belong to the lane `replay` |
| 89 what uses an action | done | Asks before deleting only if something uses it, and names it. Listed on the page |
| 90 recordings and insight of an action | done | Row menu and panel. Needs `event_filters` of the replay list |
| 91 delete and duplicate on the page | done | In the panel |
| 92 tags and filters of actions | done | |
| 93 destinations of an action | done | Listed on the page. "New destination" opens a form with the action, and on the page of an event with the event |
| 94 matching events | done | At once, last 24 hours, also unsaved. Unsaved ones show the newest 50 |
| 95 duplicate an action | done | A filled form, nothing is stored before Save |
| 96 page of an event or property | partly | Owner, primary property and the number of queries in 30 days, which begins at 0 with this version. No pictures, as agreed |
| 97 link to a definition | done | Also to its open editor, with `?edit=true` |
| 98 properties of an event | done | In the list and on the page, with examples of the newest event |
| 99 recordings with an event | done | |
| 100 several definitions | done | Tags, verify, hide. Events only, as in PostHog; the server can do properties too |
| 101 tags, sorting | done | |
| 102 create an event | done | |
| 103 tags are chosen | done | |
| 104 edit in a panel | done | Better here, kept |
| 105 stop storing an event | done | When its definition is deleted. Only for admins of the project, and not for events that start with `$` |
| 106 keys | done | `mod+alt+n`, `mod+alt+f`, and `mod+alt+s` to save |

31 entries: 30 done, 1 partly (96), none left out.

Asked for by the lane `parts`: `event_definitions/?search=` finds each word by itself. `property_definitions/` did already. Both have a test.

## Pages compared with PostHog

| Page | Still different |
|---|---|
| Cohorts | "Calculate now" is ours |
| Cohort | No "Email this cohort" and no real-time cohorts (products that do not exist here). Columns of the persons are not in the address of the page |
| New cohort | No area to drop a file on |
| Criteria | Same choices and names. The choice of the criterion is a plain list without groups. Rows are built as before: one control below the other, not a sentence |
| Actions | - |
| Action | Tags are saved at once, not with the form |
| Event definitions | - |
| Property definitions | - |
| Page of an event or property | No pictures. "Edit" opens the panel (104) |
| Ingestion warnings | Says what to do about each, which is ours |
| History | Events and properties are two tabs; PostHog mixes them in one list |

## Changes of the API

`web/openapi.json` and `schema.d.ts` were not touched. They have to be made anew in the round.
Migration `postgres/0066_event_owners.sql`: `owner` and `primary_property` of `event_definitions`, and the table `event_queries`.

- `POST event_definitions/`, `POST event_definitions/bulk_update/`, `POST property_definitions/bulk_update/`
- `GET event_definitions/tags/`, `GET property_definitions/tags/`
- `event_definitions/`: rows have `query_usage_30_day`
- `event_definitions/`: rows have `owner` and `primary_property`, and `PATCH` takes them. The owner must be a member of the organisation
- `GET event_definitions/:id/references/`, `GET actions/:id/references/`
- `event_definitions/`: `search` takes words in any order
- `property_definitions/`: `verified`, `tags`, `ordering`, `exclude_core_properties`
- `POST actions/preview/`: `hours` and `limit`; rows have `person_id` and `library`
- `POST cohorts/`: a static one can have `filters`. Before, they were dropped without a word
- `GET cohorts/:id/used_in/`: `experiments`
- `GET cohorts/:id/persons/`: `person_ids`

## Wanted from others

- **shell**: `app/kinds.ts` leads recents of `event_definition` and `property_definition` to the list with `?q=`. They have pages now:
  `data-management/events/<id>` and `data-management/properties/<id>`.
- **replay**: PostHog shows the value of the primary property beside the event in the list of a recording. It is `primary_property` of
  `event_definitions/`; those of the libraries are in `features/definitions/primary-property.tsx` (`builtInPrimary`).
- **nobody yet**: `GET /api/projects/:id/tags/`, which `TagEditor` asks for. Not made here, as it is about all kinds of things.

## Queries of an event in 30 days

- `crates/query/src/engine.rs`, end of `run_for`: a query that ran, and did not come from the cache, is given to `Usage` (`usage.rs`). That happens after
  the answer is there, only in memory, and returns no error. At most 100 names of one query and 10,000 between two times of writing.
- `app_query::run` writes the counts once a minute, and when the server stops, with one statement for at most 5 seconds. If it fails, that minute is lost.
- Counted are insights, the persons behind them, SQL (`event = '…'` and `event IN (…)`) and AI and web queries that name an event, also those of
  alerts. Names behind an action count too. Not counted: lists of events and sessions, so that looking at the page of an event does not raise its number.
- It is about events and not about properties.
- **How it merges:** tried with `git merge-tree`. `engine.rs` merges without conflicts with `insights`, `people`, `sql` and `mcp` together.
  `query/src/lib.rs` has one conflict, between `people` (`mod sessions_query;`) and `mcp` (`mod system;`), not from here: keep both lines.
  `definitions/src/lib.rs` has one between this lane (`mod bulk;`) and `settings` (`mod drops;`): keep both lines. This lane has none with any other.

## Stars, recents and folders (asked for by `shell`)

Pages of a cohort, an action, an event and a property call `useRecent` and have `StarButton`. Cohorts and actions also have `FolderOf` and
"Move to another folder" in the panel. Events and properties have none of the two, as they are in no folder, neither in PostHog nor in `kinds.ts`.

## `docs/differences.md`

- "New rules that drop events cannot be made in the app" changes: an event can be dropped when its definition is deleted. Other rules still cannot.
- "`actionId`, `actionSteps` and `source` do not work in an `EventsQuery`" looks out of date: `crates/query/src/events_query.rs` reads `actionId`.

## Likely to break in the round

**Compiler**
- Everything from other lanes: `components/scene`, `back-link`, `bulk-bar`, `filter-bar`, `tag-editor`, `lib/labels`, `lib/shortcuts`, `lib/list-memory`
  (parts), `app/star`, `app/folders` (shell), `features/persons/person-card` (people), `features/discussion` (settings), `features/insights/links`
  (insights), `event_filters` in the search of the replay list (replay). This branch does not compile without them.
- `startEditing` of `SceneHeader` (parts, da7f85ab) and `FolderOf` (shell).
- `ref` as a prop of `StarButton` and `MoveToFolder`: a text, while React has its own meaning for the name.
- `exactOptionalPropertyTypes`, and the union of `PropertyFilter` in `features/actions/steps.ts`.

**Server**
- `usage.rs`: the patterns of `in_sql`, and the statement that deletes old days and adds new ones in one go.
- Whoever writes a `QueryEngine` of its own for tests needs nothing: `save_usage` does nothing by default.
- The strict jsonpath in `references.rs` and `cohorts/src/actions.rs`, and the new statement for experiments in `usage`.
- `name ILIKE ALL($2)` with an empty list, which must find everything.

**Tests**
- The list of cohorts needs `features/persons/people-tabs`, and the page of a cohort `persons-table` and `search` (people). "Persons" and "Cohorts" are now
  links in the tabs and in the sidebar.
- `destinations/new?action=` and `?event=` need the lane `ai`; without it the types of the search do not fit.
- New cohorts and actions have no form any more: the name is the box in the head, and Save takes over what is typed there.
- Names of buttons in tables ("More", "Expand", boxes), headings that have a button inside, and dialogs in dialogs ("Discard the selection?").
- Old tests elsewhere that look for "Upload a list", "Create cohort", "Create action", "Save changes" or "Group 1".

**Pictures** of all pages of this lane have to be taken anew. New: `cohort-history`, `cohort-add-users`, `action-delete`, and those of `definitions.spec.ts`.

**Load:** each matching list reads one day of events of one name or action. The preview of unsaved groups runs 0.8 s after the last change, with the
limits it had before.
