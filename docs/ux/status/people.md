# Lane `people`: activity, sessions, persons and groups

The lane is merged, and v0.2.0 was compiled and tested as a whole. What each run showed is in the report of the round; what is not fully done stands in [LEFT.md](../LEFT.md), and differences that stay in [differences.md](../../differences.md).

## Entries of `4-people-replay.md`

| Entry | State | Note |
|---|---|---|
| 45 event to person | done | The name in each row opens the card, a second click the person |
| 46 event to recording | done | Button in each row, off with a reason. All rows ask together whether there is one |
| 47 menu of an event | done | Create action, copy link, issue, LLM trace, try in insights |
| 48 details under the row | done | Several at once. Tabs: exception, conversation, survey, properties, metadata, flags, `$set`, `$set_once`, raw. The panel at the side stays for links with `open=` |
| 49 the last query | done | For each project in this browser, through `useListMemory` |
| 50 titles of columns | done | Sort, edit, add left or right, pin, remove, absolute or relative time. A value filters by a button beside it that comes with the mouse, so that marking and links go on working |
| 51 views and columns for all | done | New table `saved_views`; columns for everybody in the setting `live_events_columns`, as in PostHog |
| 52 last hour | done | Buttons for 24 hours, 7 and 30 days |
| 53 export | done | CSV, XLSX, JSON of current, selected or all columns, up to 10,000 rows; copy as CSV, JSON or Excel. Can be stopped |
| 54 tabs | done | Explore, Sessions, Live. One entry "Activity" in the sidebar |
| 55 sessions | done | New `SessionsQuery`. Cannot be sorted by the person, who is looked up only for the rows of the page |
| 56 page of a session | done | Facts, measures, properties, attribution, URLs, player, events with a jump into the recording |
| 57 live: filters and links | done | With users online and recordings that run now, by `GET session_recordings/live` of lane `replay` (data in the last 5 minutes). Properties only with "equals", as in PostHog |
| 58 live: details, distinct ID | done | Kept |
| 59 card of a person | done | `PersonName` of `person-card.tsx` |
| 60 columns of persons | done | Any property or SQL, order on the server, views. "Last seen" is a ready view, from the events of 90 days |
| 61 list as a cohort | done | A new static cohort, or a static one that exists already |
| 62 several persons | done | Kept, with `BulkBar`; also a button in each row |
| 63 events of a person | done | The table of the explorer, 24 hours at the start, state in the address, views of its own |
| 64 recordings of a person | done | `RecordingsFor` |
| 65 exceptions, surveys, logs, history | partly | All tabs are there. The history names the properties that changed and not their values: our log leaves values out on purpose, as many can read it |
| 66 edit in place | done | |
| 67 hiding is remembered | done | |
| 68 merge | done | Kept |
| 69 split IDs | done | One dialog with both ways |
| 70 delete with recordings | done | Asks for the word `delete`. Runs twice, now and after 30 minutes, for recordings that were still arriving |
| 71 distinct ID in the header | done | |
| 72 session ID in the search | done | Also a link to the page of the session |
| 73 list of groups | done | |
| 74 page of a group | done | Overview, properties, events, recordings, related people and groups, flags, history |
| 75 rename a type | done | Kept on the list |
| 106 keys | partly | `f` for a filter on all lists here. Nothing here is made by hand, so there is no key for "new" |
| 107 recording behind a number | done | By `PersonRecordingButton` of lane `replay`; this lane has the button in the card of the person |

31 done, 2 partly (65, 106), 0 not.

From other lanes: `accept` of `FilterBar` leaves properties of other types of groups out of a list of groups. The boxes to search in (persons, groups, distinct ID of the
live page) use `useSearchText` of `lib/search-text.ts`; persons and groups with `useListMemory`. **Columns for the export of persons** are done (`columns`, and "Important columns" in the menu). **`useRecent` and `StarButton`** are on the
pages of a person, a group and a session. The **mock of `persons/`** lets filters of type `cohort` through. The **log viewer** is in the tab of a person; it gets
the uuid of the person and not a distinct ID, as `personId` of the server is one. **Columns where a cohort shows its persons**: ready, but the page is in the folder
of `data`, see below.

## Pages that were compared, and what still differs

| Page | Still different |
|---|---|
| Explore | The column `*` with the whole event is left out: the row opens instead. "Open as SQL" is off for test users, cohorts, groups and elements: these conditions have no SQL that we could write. Which columns are pinned is kept in the browser and not in the view |
| Sessions, session | No notes or summary by AI |
| Persons | "Export all persons as CSV" is an entry of its own: files of the browser end at 10,000 rows, this one does not |
| Person | "Merge" and the tabs "Related groups" and "Distinct IDs" as before. No feed, no notes |
| Group | The overview has two fixed cards: there are no measures of usage to choose. Search in its properties is in the tab "Properties" |

## Changes of the API

- `GET persons/`: `order_by`. `GET groups/`: `properties`, `order_by`. HogQL other than properties and columns needs the scope `query:read`.
- `GET persons/export/`: `columns`, a JSON list of `id`, `name`, `distinct_id`, `other_distinct_ids`, `is_identified`, `first_seen`, `properties.<name>`, `other_properties`.
- `DELETE persons/:id/` and `POST persons/bulk_delete/`: `delete_recordings`; the answer has `recordings_queued_for_deletion`.
- New: `GET, POST saved_views/`, `PATCH, DELETE saved_views/:id/`.
- `GET live_events/`: `properties`, a JSON object of names and values.
- New query `SessionsQuery`: select, where, orderBy, properties, eventProperties, event, actionId, personId, after, before, limit, offset.
- Migrations 0064 (deletions with recordings) and 0065 (saved views). `openapi.json` and `schema.d.ts` have to be made again.
