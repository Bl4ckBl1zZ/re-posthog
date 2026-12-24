# Lane `replay`: session replay

Branch `ux/replay`. **Nothing here was compiled, type-checked, linted or tested**, neither Rust nor web. The tests were written and not run.
The branch does not compile alone: it uses parts of seven other lanes (see "Likely to break").

45 entries: 39 done, 2 partly, 4 not.

## Entries

| # | Entry | State | |
|---|---|---|---|
| 1 | List and player on one page | done | List left, player right, the edge can be moved, T hides the list. The open one is in the address |
| 2 | Watched and unwatched | done | Dot and bold name, names of others who watched, "Hide my viewed" and "Hide all viewed". Marked after 3 seconds |
| 3 | Filters apply at once | done | Chips above the list, each can be changed and removed there |
| 4 | Saved filters in the list | done | Menu, "Saved filter changed" with update, copy and revert; table with search and creator, rename, undo |
| 5 | The list remembers | done | Filters and order by project, the rest of the choices by browser |
| 6 | Short ones hidden | done | More than 5 seconds of use. "0" shows all |
| 7 | One search for every filter | done | `TaxonomicPicker` |
| 8 | Match any | done | Dates, length, person and the choice for test users always count |
| 9 | More kinds of filter | partly | Events with their own properties, actions, visited page, level, clicks, keys, web or mobile. **Not by the text of comments or by mouse activity** |
| 10 | More in each row | done | Browser, device, system, country, clicks, keys, errors, live, "Up next" |
| 11 | Bulk actions | done | Collection, watched or not (with undo), delete; Shift for a range |
| 12 | Reload | done | |
| 13 | More orders | done | Also by activity. The row shows what it is sorted by |
| 14 | Templates | done | Own texts, tab beside the filters |
| 15 | Starts by itself | done | |
| 16 | Next recording | done | N, button with its name, countdown of 3 seconds at the end; older, newer or off |
| 17 | Speed and skipping remembered | done | Also sound |
| 18 | Keys | done | Space, F, M, N, arrows, Alt with arrows, 0 to 7, C, E, S, T. They also work after a click on a button |
| 19 | One list | done | Events, console, requests, comments, breaks, tab in the background; choices are remembered |
| 20 | A click only jumps | done | The arrow opens the details |
| 21 | Details of an event | done | All properties, insight, such events, issue, link to the moment. The value of the primary property is beside the event |
| 22 | Marks on the timeline | done | Name and time on hover, a click goes to the mark |
| 23 | Back and forward | done | 10 seconds, more at a higher speed |
| 24 | Page and window | done | Address with copy and link; follow one window |
| 25 | Facts of the session | done | Session, person, device; each can become a filter; person properties can be pinned |
| 26 | Name leads to the person | done | `PersonName` of lane `people` |
| 27 | Comments and emoji | done | Through `features/discussion`. The moment is the start of the text, `[1:23] …`, as its table has no field for a time |
| 28 | Screenshot, clip, export | partly | Screenshot (PNG) and JSON. **No clips, GIF or MP4**: they need a browser on the server, and the task says not to build them. Pictures of other servers are missing in a screenshot |
| 29 | Pictures and fonts of others | not | On purpose: only after a click, or their servers see who watches (`docs/differences.md`) |
| 30 | Stylesheets of others | not | On purpose: a sheet can read parts of the page (`docs/differences.md`) |
| 31 | Summaries by AI | not | Known; there is nothing on the server for it |
| 32 | GitHub or Linear issue | not | There is no such connection for recordings |
| 33 | Waterfall | done | Tab "Network" in dev mode |
| 34 | Look into the DOM | done | Stops the player and lets the tools of the browser in. The frame stays without scripts |
| 35 | Three clocks | done | |
| 36 | Speed 3× | done | |
| 37 | Kiosk and live number | done | |
| 38 | A playlist plays in place | done | Starts at the first that was not watched; "Add recordings" in a large dialog |
| 39 | Page of playlists | done | "Collections": search, creator, date, pin, duplicate, watch next. Three of PostHog's six ready lists, see below |
| 40 | Where it is already | done | Ticks, and a number on the button |
| 41 | Private link at a time | done | |
| 42 | Embed and inspector | done | |
| 43 | Settings save at once | done | Patterns one by one with a box to try them, variants from the flag |
| 44 | Trigger groups | done | Add, change, delete, made from the older conditions |
| 107 | Recording behind a number | done | Built by lane `insights` in its own list of persons, with `RecordingDialog` of this lane |

## Pages compared, and what still differs

- **List and player** (`SessionRecordings.tsx`, `playlist`, `player`): no "Load recording file" (needs a licence there). PostHog has a button for clips.
  Ours has one more button, for pictures of other servers.
- **Collections** (`collections`): the ready lists "commented", "exported" and "frustrated" are missing. The first needs a query on comments, the others
  need data that we do not keep. The recordings in a collection cannot be sorted there. "New collection" makes one at once, as in PostHog, but
  `?new=true` asks for a name first, so that a link alone never stores anything.
- **Settings**: web and mobile share one form for the conditions; PostHog has tabs. Authorised domains can still be changed, PostHog only shows them.
  The selector for masking is one more field, as SDKs know it. Retention has our own numbers of days.
- **Kiosk**: the filters are in the address. PostHog has a form with the same fields.
- **Shared recording**: the same player and inspector. No events, on purpose: they can hold personal data.

## Rows of `docs/differences.md`

- Line 103 (paths of funnels) and what it says of recordings behind numbers: lane `insights` decides.
- Line 129 becomes shorter. Still left out: a choice ("or") inside of other filters, events that must *not* have happened, inactive time, both kinds of
  length at once, comments, console messages other than "contains" and levels, people in an experiment. The page names each of them.
- Line 130 (no editor for trigger groups) goes.
- Line 131 becomes: no summaries by AI. Point 3 of the summary ("Recordings have no comments") goes, its second sentence stays.
- Lines 132, 133, 134 and point 5 stay.
- New: no clips, GIF and MP4 of recordings; three ready collections less; the time of a comment is a part of its text.
  Comments that PostHog has on recordings show at no moment unless their text begins with one.

## Wanted from others

- **data**: migration `0066` (`event_definitions.primary_property`) has to be merged before or with this branch, or the events of a recording fail.
- **settings**: a time in the table of comments, and a way to ask which recordings have comments. Then the filter by comment, the list "commented" and
  the comments of PostHog at their moment can follow. The names of settings in the search of all settings: "Record user sessions", "Log capture",
  "Canvas capture", "Recording conditions", "Privacy and masking", "Network capture", "Network headers and payloads", "Authorized domains", "Data retention".
- **shell**: things of the kind `session_recording_playlist` are called "Collection" on their pages now.
- **people**: `<RecordingsFor filter={{ person: id }} />` from `@/features/replay/recordings-list` for the tab of a person, and `group: { type, key }` for a group.
- **Whoever collects the round**: `crates/migrate/tests/forgotten/ledger.json` can ask for `recording_playlists.pinned` and `updated_at`, and for the table
  `recording_views`. The move from PostHog is over, so they are ours alone ("own"). `openapi.json` and `schema.d.ts` have to be made anew.

## Changes of the API

All below `/api/projects/{team_id}/session_recordings`. Nothing was taken away.

- List: `match`, `event_filters`, `console_levels`, `click_count_min`, `keypress_count_min`, `snapshot_source`, `hide_viewed`.
- A recording has `activity_score`, `viewed` and `viewers` more.
- `POST /viewed`, `POST /batch_check_exists`, `GET /live`, `GET /properties?session_ids=`.
- Events of a recording have `primary` more.
- Playlists: `pinned`, `updated_at`, `created_by_name`, `watched_count`, and `contains` with `?session_id=`. `POST` takes `copy_of`; `PATCH` takes `pinned` and
  `deleted: false`, which brings one back. `POST /playlists/{id}/recordings/bulk_add` and `bulk_remove`.
- `GET /built_in_playlists` and `/built_in_playlists/{history|shared|expiring}/recordings`.
- Sharing: `show_inspector`.
- Migration `0062`: table `recording_views`; `recording_playlists.pinned` and `updated_at`. `0063` was not needed.

## Likely to break on the first compile

- **Imports of other lanes**: `parts` (scene, back-link, list-memory, shortcuts, taxonomic-picker, labels, `toast.undo`, `disabledReason`, `rowMenu`, `size` and
  `withTime` of the date picker), `people` (`PersonName`, `PropertiesTable`), `settings` (`features/discussion`), `insights` (`newInsightLink`), `shell`
  (`app/star`, `app/folders`), `logs` (search of the route `traces`), `data` (migration 0066). By a search in the text, each name is exported there; types were not checked.
- **Types**: `exactOptionalPropertyTypes` where `undefined` is passed on, spread links in `LinkButton` and `Link`, `Select<Masking | 'own'>`.
- **SQL that never ran**: the list with `match=any`, the primary property (`transform` for the key of `JSONType`), `recording_views`, the ready lists, `properties`.
- **Tests**: labels from `eventLabel`; lists that only draw what is seen have no height in happy-dom, so the test of the inspector looks at buttons, not at rows.
- **Pictures** of the replay pages in the e2e run are all new. Tests of other lanes that look for "Playlists" or for the old table of recordings have to change.
