# Lane `dashboards`: dashboards, home page, annotations

The lane is merged, and v0.2.0 was compiled and tested as a whole. What each run showed is in the report of the round; what is not fully done stands in [LEFT.md](../LEFT.md), and differences that stay in [differences.md](../../differences.md).

## Entries

| Entry | State | What |
|---|---|---|
| 1, move and resize | done | At any time, by the head or the free places of a tile, from the left, right, bottom and both lower corners. Saves itself, one request after the other; the browser asks only while something is on its way |
| 2, undo and redo | done | Ctrl/Cmd+Z, Ctrl/Cmd+Shift+Z, and a button in the head. Up to 50 steps, as long as the page is open |
| 3, remove a tile | done | No question, message with Undo, which brings back everything the tile had. "Delete insight everywhere" is an entry of the menu, with a question that names the other dashboards; the message has room for one button only |
| 4, view and edit | done | Both in the menu, with the filters of the dashboard |
| 5, rename | done | Menu, and in place in the info window of the tile |
| 6, duplicate | done | All kinds. The copy of an insight is an insight of its own, since a dashboard shows each only once |
| 7, own filters | done | "Set override": dates, interval, conditions, test users, breakdown, or ignore the dashboard |
| 8, export of a tile | done | PNG, CSV, XLSX, copy as PNG, copy as CSV. Made in the browser |
| 9, alerts of a tile | done | List and form of the lane `web` over the dashboard |
| 10, display options | done | Legend (trends only), values, trend lines, scale and look. It changes the insight, as in PostHog |
| 11, info window | done | Kind, dates, series, conditions, breakdown, who and when |
| 12, zoom | done | Dragging over a chart sets the dates of the dashboard, unless the tile has its own or ignores the dashboard |
| 13, right click | partly | Filter by this result, people, recordings, SQL editor. "Filter by this" works for a value of a breakdown by a property of events, people, sessions or groups. Not for cohorts, ranges of numbers and cleaned addresses, as no simple condition stands for them. Not on rows of SQL results: their columns are not properties. The SQL editor is offered for SQL tiles only |
| 14, spacing and packing | done | "Customize", with the names and values of PostHog |
| 15, size and place by menu | done | Better here, stays; now at any time and with undo |
| 16, move and copy | done | Submenu with 15 dashboards, pinned first, then a search. The message links to the other dashboard; a move has Undo, with its old place |
| 17, text editor | done | One box that shows the text as it will look; the signs are only seen where the cursor is. Buttons and keys. What is stored is Markdown |
| 18, image tile | done | Upload by choice or drop, 4 MB, PNG, JPEG, GIF, WebP. Whole or filling the tile, position, text in its place |
| 19, several widgets | done | Cards by product, any number at once. Each is set up afterwards in its menu |
| 20, groups | done | Better here, stays. New: drag tiles between groups, add into a group, copy a group to another dashboard, move it up and down, empty groups, the open tab in the address |
| 21, new insight | done | Trend, funnel, retention, paths, stickiness, lifecycle, SQL. Saving it puts it here (by `insights` and `sql`) |
| 22, new tile in sight | done | Scrolls there and marks it for a moment |
| 23, name and description | done | In place, with Undo |
| 24, tags | done | Panel, from those of the project |
| 25, PNG and PDF | done | All tiles load first. The picture is made in the browser; the PDF goes through the print window of the browser, where "Save as PDF" is chosen |
| 26, keys | done | Refresh, dates, filter, insight, text, undo, redo, with a window that lists them |
| 27, template form | done | Name, description, tags, who can use it, and events to ask for |
| 28, notebook, other project | partly | Copy to another project: done. Notebooks do not exist here |
| 29, links to a part | done | `/sharing`, `/subscriptions`, `/subscriptions/<id or new>`, `/tiles/<id or new>`, `highlightInsightId`, `query_filters`, `query_variables`. `tileType` only once `shell` has changed one line, see below |
| 30, subscribe | done | Button with the number, by `web` |
| 31, sharing seen | done | "Sharing" and "On" |
| 32, Back undoes a filter | done | Also quick filters, variables and the result filter |
| 33, interval | done | "grouped by" |
| 34, comparison, test users | done | Behind the three dots |
| 35, unsaved filters | done | How many, which, Discard, Save filters |
| 36, preview | done | From 35 insights on |
| 37, times of day | done | Fixed dates with a time, rolling ones, exact ones |
| 38, auto refresh remembered | done | By the browser, for all dashboards and the home page |
| 39, short auto refresh | done | Better here, stays; 30 minutes added, a link still wins |
| 40, order in which tiles fill | not | On purpose, `docs/differences.md`: two queries at a time, for small servers |
| 41, progress and stop | done | "Refreshing 3 of 10", Cancel, "Last refreshed" |
| 42, filters of the list | done | All or mine, pinned, tags, shared, folder, made by |
| 43, remembered | done | In the address and the browser |
| 44, pin | done | In each row |
| 45, what a row shows | done | Description, folder, created, last accessed, last viewed by you, tags to click |
| 46, many at once | done | Folder, tags (add, remove, replace, with Undo), delete |
| 47, home page | done | "Set as my homepage" for oneself (it also makes "Home" open it), one for the project beside it in the panel |
| 48, new with one click | done | "Start from scratch"; a template without events too |
| 49, events of a template | done | The picker of events |
| 50, templates | done | Search, edit, who can use them, copy to a project (one's own only), delete, create a dashboard |
| 51, 52, 54 | done | Better here, unchanged |
| 53, embed | done | Width, height, preview |
| 55, add on the chart | done | "+" below a period, with its date filled in |
| 56, read on the chart | done | All of a period, who and when, edit, delete |
| 57, one insight or dashboard | done | Four scopes |
| 58, undo | done | Deleted at once |
| 59, small things | done | Emoji, Ctrl/Cmd+Enter, link to one, sorting, created |
| 60, search | done | Better here, stays |

Of 60 entries 57 are done, 2 partly (13, 28) and 1 was left as it is on purpose (40).

## Compared with PostHog's layout

| Page | The same | Still different |
|---|---|---|
| Dashboard | Head with Subscribe, Undo, keys, Share, Customize, Add; filter row in this order, unsaved filters in it, refresh at the right; panel with tags, folder, actions, delete last; empty page; full screen with one button | Our quick filters stand in the filter row and in the panel. Pin is in the panel. Discussion and history are in the panel, not in a panel of their own. No notebook, no terraform, no access control |
| Tile | Head with colour, title, info, menu, "Refresh" at the mouse; own dates and filters above the title; order of the menu; no line below | "Size and place" is only here |
| List | Tabs, search left, "Filter to" right, columns and row menu | "Recently deleted" is only here. "Manage templates" opens a window, not a page |
| New dashboard | Search, start from scratch, cards | No pictures on the cards: PostHog's are its own |
| Home | Greeting, box, suggestions, pinned dashboards, recents, favourites | PostHog's box asks its assistant, ours searches. A dashboard can stand below, which is only here |
| Annotations | Table, scope filter, form | A search is only here |

Fresh eyes on the running app are still needed: all of this was compared by reading code.

## Added after the first report

**Subscribe and Alerts** (`ux/web`, be0f2cd3)
- Nothing here uses `MessagesMenu`. The bar of a dashboard has `SubscriptionButton`.
- "Alerts" in the menu of a tile opens `ManageAlerts` of `ux/web` directly, **not** through `AlertButton`. That one keeps its dialog beside its trigger: in the menu
  the dialog would go when the menu closes, and around the menu it would ask for the alerts of every tile, only for a number that the entry does not show.
- `ManageSubscriptions` stays for the links in messages (`?open=subscriptions&subscription=<id>`), as `SubscriptionButton` cannot be opened by an address.

**Pictures** (`uploads.rs`), read as an attacker
- Was right already: the kind comes from the first bytes, never from the name or from what the client says (PNG, JPEG, GIF, WebP; no SVG, no HTML), also for each
  picture that came along from PostHog, when it is shown; 4 MB each; a policy of its own (`default-src 'none'; sandbox`); all files go with the project.
- New: at most 1000 pictures in a project, those from PostHog included. The rights are checked before the body is read. `nosniff` is set here too, and not only by the
  server around it. The row is written before the file, and goes again if the file cannot be stored, so no file stays that nothing knows of.
- Uploading needs the right to change dashboards. Seeing a picture needs no account, only its address with a random UUID (122 bits), which no list gives to strangers.
  **It stays visible to those who know the address, also after sharing is turned off**, until the project is deleted.
- Pictures that no text uses any more are not removed, and count.

**Names of props**: compared with `ux/insights` (aff0d2d3). `noteSlot` and `onZoom` are as used here.

## Changes of the API

All below `/api/projects/{id}/` unless written out.

- `POST dashboards/{id}/duplicate_tile/` `{tile_id}`; `POST dashboards/{id}/copy_to_project/` `{to_project}`; both answer with the dashboard
- `PATCH dashboards/{id}/`: `grid_spacing`, `layout_compaction`; a new tile takes all fields of a tile
- Dashboards have `last_viewed_at`, of the one who asks
- `GET home/`: `own_dashboard`, `project_dashboard`. `PATCH home/`: `primary_dashboard` changes **only that of the one who asks** (before: that of the project),
  `project_dashboard` that of the project, `use_project: true` forgets the own one
- `dashboard_templates/`: `scope` `organization`, `is_own`; `PATCH dashboard_templates/{id}/`; `POST dashboard_templates/{id}/copy/` `{to_project}`
- `POST uploaded_media/` `{name, data}` (base64), and `GET /uploaded_media/{id}` without an account, as shared dashboards show these pictures
- Annotations: `emoji`, `dashboard_item`, `dashboard_id`, `GET annotations/{id}/`; `DELETE` only hides, `PATCH {deleted: false}` brings back
- Migrations 0059 and 0060
