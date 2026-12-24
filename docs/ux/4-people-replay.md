# UX flow differences: people, events, data management and session replay

Code was only read, on 2026-12-24. Nothing was built, tested or opened in a browser. Ours: commit `8aba6a18`. Nothing under `ee/` of PostHog was opened.

Paths: **F/** is `web/src/features/` of ours. **SR/** is `frontend/src/scenes/session-recordings/` of PostHog. Other PostHog paths start at its root. Line numbers can be off by a line or two; a PostHog file without a number was read, or found by search, as a whole.

PostHog's replay page is described in its present default layout (list left, player right). Its header can switch to the classic one.

## Counts

| Kind | HIGH | MEDIUM | LOW | Total |
| --- | ---: | ---: | ---: | ---: |
| MISSING | 8 | 32 | 26 | 66 |
| DIFFERENT FLOW | 4 | 13 | 10 | 27 |
| DIFFERENT DEFAULT | 1 | 2 | 3 | 6 |
| BETTER HERE | 0 | 0 | 8 | 8 |
| Total | 13 | 47 | 47 | 107 |

KNOWN (in docs/differences.md): 9. NEW: 98.


## Session replay: list and filters

### 1. List and player are on one page

- **In PostHog:** Open Replay: list at the left, player at the right, first recording already opened. Click another row and it plays in place; the list, its scroll position and filters stay. The address keeps `sessionRecordingId`.
- **Here:** Open Replay: only a table. Click a row, a new page opens. Go Back, find your place, click the next one.
- **Kind:** DIFFERENT FLOW. **Noticed:** HIGH. **Effort:** M/L, frontend only. **NEW**
- **Evidence:** PostHog `SR/playlist/SessionRecordingsPlaylist.tsx:53,145-190,327-353; SR/playlist/sessionRecordingsPlaylistLogic.ts:2273-2287,2533-2577`; ours `F/replay/list-page.tsx:104-145; F/replay/recording-table.tsx:107`

### 2. Watched and unwatched recordings

- **In PostHog:** A recording counts as watched once it was opened. Unwatched ones have a dot; the list can hide those I or anybody watched (remembered); mark several as watched or not; the player shows who else watched.
- **Here:** Nothing is recorded, so nobody knows which recordings were seen.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `SR/playlist/SessionRecordingPreview.tsx:247-249; SR/playlist/ReplayBulkBar.tsx:50-95; SR/playlist/listViewMenuItems.tsx; SR/player/sessionRecordingPlayerLogic.ts:3348`; ours `no hit for viewed/watched in F/replay, nor for a stored view in crates/ (only the copy tool names it)`

### 3. Filters apply at once and stay visible

- **In PostHog:** Add a filter in the bar above the list. The list reloads at once. Each filter is a chip that you change or remove with one click.
- **Here:** Press “Filters”, fill a form of 12 fields, press “Apply filters”, the form closes. After that only “Filters (3)” is visible; to see or remove one, open the form, change it, apply again.
- **Kind:** DIFFERENT FLOW. **Noticed:** HIGH. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/filters/RecordingsUniversalFiltersEmbed.tsx:791-867; SR/playlist/ReplayFilterBar.tsx; SR/playlist/FilterChips.tsx`; ours `F/replay/list-page.tsx:75-103; F/replay/filter-form.tsx:40-55,115-119`

### 4. Saved filters are used and changed in the list

- **In PostHog:** Pick a saved filter from a dropdown in the list. Change something and it says “edited”, with save changes, discard, or save as a copy. A tab lists them with search, creator and copy link; deleting can be undone.
- **Here:** “Save filters” makes a playlist. To use it: Playlists, open it, “Show what fits the filters”. The list does not say which saved filter is on, and its filters cannot be changed later, only saved again under a new name.
- **Kind:** DIFFERENT FLOW. **Noticed:** HIGH. **Effort:** M, frontend only (PATCH of a playlist accepts `filters`). **NEW**
- **Evidence:** PostHog `SR/playlist/SavedFilterSelect.tsx; SR/playlist/SavedFilterEditedBar.tsx; SR/filters/SavedFilters.tsx; SR/filters/sessionRecordingSavedFiltersLogic.ts:291`; ours `F/replay/list-page.tsx:83-85,146-152; F/replay/playlist-page.tsx:77-86; crates/replay/src/api/playlists.rs:61`

### 5. The list remembers filters, order and the test-user choice

- **In PostHog:** Come back to Replay from the menu: the last filters of this project, the order and the choice for test users are still there.
- **Here:** They are only in the address. Opening Replay from the menu starts from nothing.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/playlist/sessionRecordingsPlaylistLogic.ts:233-252,269-272,303-309,1446,1481`; ours `F/replay/list-page.tsx:25-38 (only `route.useSearch`)`

### 6. Short recordings are hidden by default

- **In PostHog:** The list starts with “active time over 5 seconds”.
- **Here:** No minimum, so visits of a second or two fill the list.
- **Kind:** DIFFERENT DEFAULT. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/playlist/sessionRecordingsPlaylistLogic.ts:173-178`; ours `F/replay/filter-form.tsx:60-61; F/replay/list-page.tsx:27`

### 7. One search field for every kind of filter

- **In PostHog:** “Add filter” searches events, actions, cohorts, properties, flags, pages and e-mails together, with suggested and recent ones.
- **Here:** Separate fields. To find one person, you must know the distinct ID or person UUID and paste it, or build a property filter.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/filters/RecordingsUniversalFiltersEmbed.tsx:438-518,591-612`; ours `F/replay/filter-form.tsx:59-113`

### 8. Match any of the filters

- **In PostHog:** Switch between “all” and “any”.
- **Here:** Always all.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M/L, backend too. **KNOWN**
- **Evidence:** PostHog `SR/filters/RecordingsUniversalFiltersEmbed.tsx:732-764`; ours `F/replay/filter-form.tsx:80,111-113; docs/differences.md:129`

### 9. Event filters with their own properties, actions, and more kinds of filter

- **In PostHog:** An event filter can have properties of its own. You can also filter by action, visited page, console level, clicks and keys, web or mobile, comments.
- **Here:** Events by name only (at most 10), text of the first page, text in the console, “with console errors”.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** L, backend too. **KNOWN**
- **Evidence:** PostHog `SR/filters/RecordingsUniversalFiltersEmbed.tsx:438-518`; ours `F/replay/filter-form.tsx:64-95; docs/differences.md:129`

### 10. More about each recording in the row

- **In PostHog:** Rows show browser, system, country and device; clicking one adds it as a filter. A mark shows live recordings.
- **Here:** No device, browser or country in the table; nothing in a row becomes a filter.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `SR/playlist/SessionRecordingPreview.tsx`; ours `F/replay/recording-table.tsx:28-97`

### 11. Bulk actions

- **In PostHog:** Select mode with “select all”: add to a collection, mark watched, remove from a collection, delete.
- **Here:** Checkboxes on each row; the only action is Delete. No “select all”.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S/M, frontend only (except watched). **NEW**
- **Evidence:** PostHog `SR/playlist/ReplayBulkBar.tsx; SR/playlist/ReplayListHeader.tsx:57-118`; ours `F/replay/list-page.tsx:88-92,120-125`

### 12. Reload the list

- **In PostHog:** A reload button in the filter bar.
- **Here:** None on the list; reload the browser page.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/playlist/ReplayFilterBar.tsx:92-103`; ours `F/replay/list-page.tsx:59-93`

### 13. Order by activity and other measures

- **In PostHog:** Order by latest, activity, duration, errors, clicks, keys, and more.
- **Here:** Order by the shown columns. The API knows `activity_score`, but no control offers it.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/playlist/SessionRecordingsPlaylistSettings.tsx:55-154`; ours `F/replay/filters.ts:5-13; F/replay/recording-table.tsx:28-97`

### 14. Templates for filters

- **In PostHog:** A tab with ready filters, such as signup flow, pricing page, rage clicks.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `SR/templates/availableTemplates.tsx`; ours `no such page in F/replay`


## Session replay: player

### 15. A recording starts by itself

- **In PostHog:** Opening a recording starts it.
- **Here:** It loads and waits. Press Play each time.
- **Kind:** DIFFERENT DEFAULT. **Noticed:** HIGH. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/sessionRecordingPlayerLogic.ts:1854-1855`; ours `F/replay/player/controller.ts:88-108`

### 16. Next recording

- **In PostHog:** “Next” button and key N. At the end the next one starts after 3 seconds; off, newer or older, remembered (default older).
- **Here:** At the end there is only “Play again”. Back, then click the next row.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/controller/PlayerController.tsx:172-263; SR/player/playerSettingsLogic.ts:265-271; SR/playlist/sessionRecordingsPlaylistLogic.ts:2300-2316`; ours `F/replay/player/player.tsx:60-67`

### 17. Speed and “skip inactivity” are remembered

- **In PostHog:** Choose 4× once and every later recording plays at 4×. The same for skipping.
- **Here:** Each recording starts at 1× with skipping on; choose again every time.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/playerSettingsLogic.ts:237-243,258-264`; ours `F/replay/player/controller.ts:95-97`

### 18. Keyboard in the player

- **In PostHog:** Space, F, ←/→ (10 s, more at higher speed), Alt+←/→ (1 s), 0 to 7 for speed, N next, M mute, C comment, E emoji, S screenshot, X clip, T list.
- **Here:** Space, F, ←/→ (always 5 s). After a click on any button, link or the speed box the keys do nothing until you click elsewhere, and Space presses that button again.
- **Kind:** DIFFERENT FLOW. **Noticed:** HIGH. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/PurePlayer.tsx:54-59,226-280; SR/player/sessionRecordingPlayerLogic.ts:2130`; ours `F/replay/player/player.tsx:25-51`

### 19. Events and console in one list

- **In PostHog:** One list in time order with events, console, network and comments; switch each on or off, with finer choices for each; the choices are remembered. Also shows inactivity and hidden windows. In the current layout it opens with “Dev mode”.
- **Here:** Separate tabs for Events, Console and Network, so you cannot see an error between two clicks. The tab goes back to Events for each recording. It is always visible, which saves a click.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/inspector/miniFiltersLogic.ts; SR/player/inspector/QuillPlayerInspectorControls.tsx:109-292; SR/player/watch/PlayerModeBar.tsx:51-79; SR/player/playerSettingsLogic.ts:322`; ours `F/replay/player/side.tsx:33-55`

### 20. A click on an event only jumps there

- **In PostHog:** Click jumps to one second before the event; a separate arrow opens the details; several can be open.
- **Here:** One click does both: opens the details and jumps to the exact moment, so the cause has just passed. Only one is open. You cannot read details without moving the player.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/inspector/components/PlayerInspectorListItem.tsx:344-346,354-428`; ours `F/replay/player/log-list.tsx:78-94`

### 21. Details of an event in the player

- **In PostHog:** Table of properties with search and choices to hide PostHog or empty ones; menu with create action, copy link, open in insights, open issue.
- **Here:** Raw JSON without search or menu.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/inspector/components/ItemEvent.tsx (menu ItemEventMenu); SR/player/inspector/QuillPlayerInspectorBottomSettings.tsx:39-109`; ours `F/replay/player/side.tsx:181-193`

### 22. Hover and marks on the timeline

- **In PostHog:** Hover shows the time under the pointer. Marks have the name of the event and can be clicked.
- **Here:** Marks have no name and no action of their own; hover shows nothing.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/controller/PlayerSeekbarTicks.tsx:71-183,230-245; SR/player/controller/PlayerSeekbarPreview.tsx:88-155`; ours `F/replay/player/timeline.tsx:21-86`

### 23. Buttons to go back and forward 10 seconds

- **In PostHog:** Buttons for −10 s, +10 s and to the start.
- **Here:** Keys only; on a phone you must hit the timeline.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/controller/PlayerController.tsx:143-170,350-358; SR/player/controller/PlayerControllerTime.tsx:182-274`; ours `F/replay/player/player.tsx:59-104`

### 24. Page and window that is shown

- **In PostHog:** The bar shows the address of the page during playback, to copy or open, and lets you choose the window.
- **Here:** The current page is not shown; the window is chosen for you.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/watch/PlayerModeBar.tsx:85-115`; ours `F/replay/player/player.tsx:53-107; F/replay/player/segments.ts`

### 25. Facts of the session beside the player

- **In PostHog:** Person, device, browser, country, duration, clicks, errors, properties you pinned, settings of the recorder and days until it expires.
- **Here:** A Person tab with distinct ID, first seen, source and properties as JSON. Device and country are only in events.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, mostly frontend. **NEW**
- **Evidence:** PostHog `SR/player/watch/RecordingOverviewPanels.tsx; SR/player/player-meta/PlayerMetaTopSettings.tsx:89-104`; ours `F/replay/player/side.tsx:258-297`

### 26. The name in the title leads to the person

- **In PostHog:** Click the name above the player.
- **Here:** The title is text. Open the Person tab, then “Open person”.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/watch/RecordingTitleBlock.tsx:87-105`; ours `F/replay/recording-page.tsx:101; F/replay/player/side.tsx:281-288`

### 27. Comments and emoji on a recording

- **In PostHog:** Press C to write at this moment, or E for an emoji. They appear on the timeline and in the list.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** L, backend too. **KNOWN**
- **Evidence:** PostHog `SR/player/PurePlayer.tsx:231-236; SR/player/PlayerFrameOverlay.tsx:57-75`; ours `docs/differences.md:131`

### 28. Screenshot, clip and export

- **In PostHog:** Picture of the moment, clip of 5 to 15 s as GIF or video, whole recording as MP4, or JSON.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** L, backend too (a browser on the server); JSON alone S/M. **NEW**
- **Evidence:** PostHog `SR/player/controller/PlayerController.tsx:265-313; SR/player/watch/QuillPlayerActionsMenu.tsx; SR/player/sessionRecordingPlayerLogic.ts:3787-3890`; ours `no such action in F/replay/recording-page.tsx or player/player.tsx`

### 29. Pictures and fonts from other servers

- **In PostHog:** Shown.
- **Here:** Not shown until you press a button in the player; the browser remembers it.
- **Kind:** DIFFERENT DEFAULT. **Noticed:** MEDIUM. **Effort:** S (decision about privacy), frontend only. **KNOWN**
- **Evidence:** PostHog `SR/player/sessionRecordingPlayerLogic.ts (no such barrier found)`; ours `F/replay/player/player.tsx:81-85; docs/differences.md:36,133`

### 30. Stylesheets from other servers

- **In PostHog:** Loaded.
- **Here:** Never loaded, also not with the button.
- **Kind:** DIFFERENT DEFAULT. **Noticed:** LOW. **Effort:** M, frontend only. **KNOWN**
- **Evidence:** PostHog `as above`; ours `docs/differences.md:134`

### 31. Summaries of recordings by AI

- **In PostHog:** Available where AI is set up; whether a self-hosted install has it was not settled.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** L, backend too. **KNOWN**
- **Evidence:** PostHog `SR/player (flag and AI dependent)`; ours `docs/differences.md:49,131`

### 32. Create an issue in GitHub or Linear from a recording

- **In PostHog:** Linked issues tab, needs an integration.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** L, backend too. **NEW**
- **Evidence:** PostHog `SR/player/sidebar/PlayerSidebarLinkedIssuesTab.tsx`; ours `no such tab in F/replay/player/side.tsx:29`

### 33. Network waterfall

- **In PostHog:** A waterfall tab in Dev mode.
- **Here:** A list only.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/watch/DebugTabBar.tsx`; ours `F/replay/player/side.tsx:50`

### 34. Look into the DOM of the recorded page

- **In PostHog:** “Inspect DOM” stops the player and lets you use the tools of the browser.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/player-meta/PlayerMetaTopSettings.tsx:53-70`; ours `no such action in F/replay/player`

### 35. Time as offset, UTC or time of the device

- **In PostHog:** Click the clock to change it; remembered.
- **Here:** Fixed.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/controller/PlayerControllerTime.tsx:150-176; SR/player/playerSettingsLogic.ts:244-257`; ours `F/replay/player/player.tsx:68-70`

### 36. Speed 3×

- **In PostHog:** 0.5, 1, 1.5, 2, 3, 4, 8, 16, with how long it will take.
- **Here:** No 3× and no duration.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/playerSettingsLogic.ts:121`; ours `F/replay/player/player.tsx:13`

### 37. Kiosk mode and number of live recordings

- **In PostHog:** A page that plays one recording after the other; the header counts live recordings.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/SessionRecordings.tsx:80,102-114`; ours `no hit for kiosk in F/replay`


## Session replay: playlists, sharing, settings

### 38. A playlist plays in place

- **In PostHog:** Opening a collection shows its list and the player. Name and description are changed in the title. “Add recordings” searches and adds from there.
- **Here:** Opening shows a table, a click leaves it. Name is changed in a dialog. You can only add a recording from its own page, one at a time.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `SR/playlist/SessionRecordingsPlaylistScene.tsx:167-255`; ours `F/replay/playlist-page.tsx:67-156 (:140)`

### 39. Page of playlists

- **In PostHog:** Search, filter by creator and date, pin, duplicate, number of unwatched, and ready collections such as watch history and shared.
- **Here:** Name, kind, number, date; order by them. No search, pin, creator or duplicate.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `SR/collections/SessionRecordingCollections.tsx:29-192; SR/collections/collectionColumns.tsx; SR/collections/BuiltInCollections.tsx`; ours `F/replay/playlists-page.tsx:41-67`

### 40. Add to playlist shows where it is already

- **In PostHog:** A list with search; collections that have it are marked, and a click removes it again.
- **Here:** A menu without search or marks. It only adds.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `SR/player/watch/QuillPinToPlaylistButton.tsx; SR/player/playlist-popover/PlaylistPopover.tsx`; ours `F/replay/recording-actions.tsx:64-82`

### 41. Share: private link at a time

- **In PostHog:** Share menu, private link, set “start at”, copy.
- **Here:** “Copy link at this time” is one click.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `SR/player/share/PlayerShare.tsx; SR/player/watch/QuillPlayerShareMenu.tsx:59`; ours `F/replay/sharing.tsx:24-115`

### 42. Share: embed and choice of the inspector

- **In PostHog:** Public link also has code to embed it, and a switch to show the inspector.
- **Here:** Switch and links only; the shared page always has console and network.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S/M, backend too. **NEW**
- **Evidence:** PostHog `frontend/src/lib/components/Sharing/SharingModal.tsx:130,424,508-525`; ours `F/replay/sharing.tsx:24-115; F/replay/player/side.tsx:58-60`

### 43. Recording settings save at once

- **In PostHog:** Each switch is saved when you change it, in sections of the project settings. URL triggers are added one by one.
- **Here:** One page with one “Save”, and a warning if you leave. URL triggers are lines of a text field; the variant of a flag is typed.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/settings/environment/SessionRecordingSettings.tsx:93-130,201-233,673-713; ReplayTriggers.tsx:116-138,303-337`; ours `F/replay/settings-page.tsx:50-74,141; F/replay/triggers.tsx`

### 44. Editor for trigger groups

- **In PostHog:** Groups of conditions can be edited, behind the flag REPLAY_TRIGGERS_V2 (not settled if it is on for self-hosted).
- **Here:** Shown, and can only be removed.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** M, frontend only. **KNOWN**
- **Evidence:** PostHog `frontend/src/scenes/settings/environment/ReplayTriggers.tsx:792; frontend/src/lib/constants.tsx:539`; ours `docs/differences.md:130`


## Events, live events, sessions

### 45. From an event to its person

- **In PostHog:** The person in each row is a link, with a card on click.
- **Here:** The person is plain text, also in the details, where the ID has no link. Copy it, open Persons, search.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** S, frontend only (`/person/$distinctId` exists). **NEW**
- **Evidence:** PostHog `frontend/src/queries/nodes/DataTable/renderColumn.tsx:359-420`; ours `F/events/explore-page.tsx:112,231-239; F/events/event-details.tsx:81-95`

### 46. From an event to its recording

- **In PostHog:** Each row has a button that opens the recording at that moment.
- **Here:** No link at all. Copy `$session_id`, or open Replay and search.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/queries/nodes/DataTable/EventRowActions.tsx:31-107; frontend/src/queries/nodes/DataTable/DataTable.tsx:751`; ours `F/events/event-details.tsx:65-146; F/events/explore-page.tsx:98-114 (links to replay exist only in errors, logs, sql)`

### 47. Menu of an event

- **In PostHog:** Create action from event, copy link, try in insights, open the issue or AI trace.
- **Here:** None. The link can be copied from the address while the panel is open.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/queries/nodes/DataTable/EventRowActions.tsx:31-107`; ours `F/events/event-details.tsx:26-146`

### 48. Details open under the row

- **In PostHog:** Expand several rows and compare them. Tabs for properties, metadata, person, flags, error, raw.
- **Here:** A click opens a panel at the side, one event at a time; it is in the address, so Back and links work. Flags and errors have no tab.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/activity/explore/EventDetails.tsx:45-210; frontend/src/queries/nodes/DataTable/DataTable.tsx:800-832`; ours `F/events/explore-page.tsx:198-226; F/events/event-details.tsx:26-58`

### 49. The explorer remembers the last query

- **In PostHog:** Leave and come back: event, filters, range and columns are as before.
- **Here:** Only the columns.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/activity/explore/eventsSceneLogic.tsx:124-128,215-225`; ours `F/events/explore-page.tsx:39-58`

### 50. Change a column from its title

- **In PostHog:** The title of a column has a menu: sort, change it, add one left or right, pin, remove. A click on a property value filters by it.
- **Here:** All through the “Columns” dialog; sort by a click on the title. Filter by a value only from the panel.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/queries/nodes/DataTable/DataTable.tsx:475-737; renderColumn.tsx:270-306`; ours `F/events/explore-page.tsx:106-113,163-175`

### 51. Saved views and default columns for the project

- **In PostHog:** Save a view with a name; save columns as default for everybody; ready views such as event counts.
- **Here:** None; columns are for this browser.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `frontend/src/queries/nodes/DataTable/TableView/TableViewSelector.tsx; frontend/src/queries/nodes/DataTable/defaultEventsQuery.ts:52-66`; ours `F/events/explore-page.tsx:39-50`

### 52. Default range of the explorer

- **In PostHog:** Last hour. If it is empty, a button offers 24 hours, then 7 and 30 days.
- **Here:** Last 24 hours. If empty, a text advises a longer range.
- **Kind:** DIFFERENT DEFAULT. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/activity/explore/defaults.ts:15,24-48`; ours `F/events/explore.ts:41; F/events/explore-page.tsx:205-215`

### 53. Export

- **In PostHog:** CSV or Excel, these or all columns, or copy as CSV, JSON or Excel.
- **Here:** CSV of these columns or JSON of all, up to 10,000 rows, with a stop button. No Excel, no copy.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/queries/nodes/DataTable/DataTableExport.tsx`; ours `F/events/explore-page.tsx:241-276; F/events/explore.ts:189`

### 54. Explorer, sessions and live events are tabs of one place

- **In PostHog:** Activity has the tabs Explore, Sessions and Live.
- **Here:** Events and Live events are entries in the menu; sessions are under Web analytics.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/activity/activitySceneTabsLogic.tsx:144-147`; ours `F/events/nav.ts; F/web-analytics/sessions-page.tsx`

### 55. Session explorer

- **In PostHog:** A table of all sessions with free columns, property filters, saved views and export.
- **Here:** A fixed table that has only sessions with a page view, so mobile and server sessions are missing.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/activity/explore/SessionsScene.tsx; frontend/src/scenes/activity/explore/defaults.ts:93-108`; ours `F/web-analytics/sessions.ts:55; F/web-analytics/sessions-page.tsx`

### 56. Page of one session

- **In PostHog:** Person, times, measures, attribution, addresses, the recording and all events of a session, with a link to share.
- **Here:** A row opens the event explorer filtered by the session. No page, no recording there.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, mostly frontend. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/sessions/SessionProfileScene.tsx:48-128; frontend/src/scenes/sessions/components/SessionDetailsCard.tsx`; ours `F/web-analytics/sessions-page.tsx:60-72`

### 57. Live events: filters and links

- **In PostHog:** Filter by event and properties. The person is a link; menu with recording and copy link; users online are counted. It goes on by itself when you return to the tab.
- **Here:** Type the exact event name or distinct ID. No property filters, no links to person or recording, no users online.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/activity/live/LiveEventsTable.tsx:74-119; LiveEventsFeed.tsx:31-108`; ours `F/events/live-page.tsx:51-110,160-190`

### 58. Live events: details and one distinct ID

- **In PostHog:** No details of an event in the feed and no field for a distinct ID.
- **Here:** A click shows all properties, and you can follow one distinct ID, which helps to test an integration.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/activity/live/LiveEventsTable.tsx:74-119 (no expandable row)`; ours `F/events/live-page.tsx:51-110,160-190`


## Persons and groups

### 59. Card of a person anywhere

- **In PostHog:** Click a person in any table: a card with main properties, link to the page and copy.
- **Here:** No card; at most a link to the page.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `products/persons/frontend/components/PersonPreview.tsx:29-117; PersonDisplay.tsx`; ours `F/persons/person-name.tsx; F/insights/persons-panel.tsx:115-128`

### 60. Columns and order of the list of persons

- **In PostHog:** Choose columns from properties, sort by any, save as a view; last seen can be on.
- **Here:** Four fixed columns, no sorting. To compare persons by plan or country you need SQL.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `products/persons/frontend/pages/PersonsScene.tsx:66-114; products/persons/frontend/logics/personsSceneLogic.ts:22-39`; ours `F/persons/persons-page.tsx:24-39`

### 61. Save the list as a cohort

- **In PostHog:** Export menu: save as a static cohort, or add to one.
- **Here:** Only CSV here. From insights and SQL it works.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S, frontend only (component exists). **NEW**
- **Evidence:** PostHog `frontend/src/queries/nodes/DataTable/DataTableExport.tsx`; ours `F/persons/persons-page.tsx:89-100; F/cohorts/save-as-cohort.tsx:25; used in F/insights/persons-panel.tsx:98 and F/sql/results.tsx:70 only`

### 62. Select and delete several persons

- **In PostHog:** One at a time.
- **Here:** Checkboxes, select all shown, delete.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `products/persons/frontend/logics/personsSceneLogic.ts:22 (delete column per row)`; ours `F/persons/persons-page.tsx:60-131`

### 63. Events of a person

- **In PostHog:** The full table of the explorer: filters, columns, rows that open, row menu, and the state in the address.
- **Here:** Date and name in a small list of 30 days, at most 1,000, details as JSON, no filter by event, not in the address.
- **Kind:** MISSING. **Noticed:** HIGH. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `products/persons/frontend/pages/PersonScene.tsx:388-420`; ours `F/persons/event-list.tsx:30-136`

### 64. Recordings of a person

- **In PostHog:** List and player inside the tab, with filters.
- **Here:** A table of the last 100. A click loads the whole app again (`<a href>`) on another page.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** M, frontend only (a real link: S). **NEW**
- **Evidence:** PostHog `products/persons/frontend/pages/PersonScene.tsx:430-465`; ours `F/persons/person-tabs.tsx:36-44,52-97`

### 65. Exceptions, surveys, logs and history of a person

- **In PostHog:** Tabs for each.
- **Here:** None of them, though errors, surveys and logs exist here.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, frontend for the first three; history backend too. **NEW**
- **Evidence:** PostHog `products/persons/frontend/pages/PersonScene.tsx:467-556`; ours `F/persons/person-page.tsx:88-122; F/persons/routes.tsx:7`

### 66. Edit a property in place

- **In PostHog:** Click the value, change it, Enter.
- **Here:** Pencil, dialog, choose the kind, Save.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/lib/components/PropertiesTable/PropertiesTable.tsx:43-53,101-119,211,570`; ours `F/persons/property-list.tsx:28-203`

### 67. Hiding properties is remembered

- **In PostHog:** Switches for PostHog and empty properties, remembered and used everywhere.
- **Here:** “Show those set by SDKs” starts on each time.
- **Kind:** DIFFERENT DEFAULT. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/lib/components/PropertiesTable/PropertiesTable.tsx:265,554-561; frontend/src/lib/logic/userPreferencesLogic.ts:12-13`; ours `F/persons/property-list.tsx:28-203`

### 68. Merge persons

- **In PostHog:** No button; only by code.
- **Here:** “Merge” on the page of the person.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `products/persons/frontend/components/MergeSplitPerson.tsx (split only)`; ours `F/persons/person-actions.tsx:25-85`

### 69. Split IDs

- **In PostHog:** One dialog: split all and choose who keeps the properties, or take out some.
- **Here:** Mark IDs in the tab “Distinct IDs”; one must stay.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `products/persons/frontend/components/MergeSplitPerson.tsx:58-131`; ours `F/persons/person-tabs.tsx:223-295`

### 70. Delete a person with recordings

- **In PostHog:** Choose to delete events, recordings, or both; type a word to confirm.
- **Here:** Events only; one click confirms. Recordings stay and must be deleted in Replay.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S/M, backend too. **NEW**
- **Evidence:** PostHog `products/persons/frontend/components/PersonDeleteModal.tsx:34-71`; ours `F/persons/person-actions.tsx:87-122`

### 71. Distinct ID in the header

- **In PostHog:** Best ID and “+N” to copy.
- **Here:** Person UUID; the IDs are in the last tab.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `products/persons/frontend/pages/PersonScene.tsx:85-118`; ours `F/persons/person-page.tsx:85-87`

### 72. Search for a session ID in Persons

- **In PostHog:** If nothing fits and it is a session ID, there is a link to its recording.
- **Here:** “Nothing found”.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `products/persons/frontend/pages/PersonsScene.tsx:38-87`; ours `F/persons/persons-page.tsx:143`

### 73. List of groups

- **In PostHog:** Columns, order, property filters, saved views.
- **Here:** Search by name; three fixed columns.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `products/groups/frontend/pages/Groups.tsx`; ours `F/persons/groups-page.tsx:48-129`

### 74. Page of a group

- **In PostHog:** Overview, properties, events, recordings, related people and groups, feature flags, history.
- **Here:** Properties, events, people.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, mostly frontend. **NEW**
- **Evidence:** PostHog `products/groups/frontend/pages/Group.tsx:133-300`; ours `F/persons/group-page.tsx:73-106; F/persons/routes.tsx:9`

### 75. Rename a type of group

- **In PostHog:** In the project settings.
- **Here:** On the list itself.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/settings/environment/GroupAnalyticsConfig.tsx`; ours `F/persons/groups-page.tsx:68,144-160`


## Cohorts

### 76. Recordings of a cohort

- **In PostHog:** Menu in the list: view session recordings.
- **Here:** Open Replay, Filters, add the cohort, Apply.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/Cohorts.tsx:130-215`; ours `F/cohorts/cohorts-page.tsx:87-106; F/replay/filter-form.tsx:104-110`

### 77. Filter the list of cohorts and export from it

- **In PostHog:** Filter by type and creator; export persons from the row menu.
- **Here:** Search only; export on the page of the cohort.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/Cohorts.tsx:76-215,221-285`; ours `F/cohorts/cohorts-page.tsx:87-106`

### 78. “Calculate now” in the list

- **In PostHog:** Not in the row menu.
- **Here:** In the row menu.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/Cohorts.tsx:130-215`; ours `F/cohorts/cohorts-page.tsx:87-106`

### 79. Duplicate a cohort with its criteria

- **In PostHog:** Duplicate as dynamic or static.
- **Here:** Only “Copy as a static cohort”. For a variant, enter all criteria again.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortEdit.tsx:354-364`; ours `F/cohorts/cohort-page.tsx:124-126`

### 80. Add people to a static cohort by hand

- **In PostHog:** Search persons and add them, when creating it or later.
- **Here:** CSV only.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, maybe backend too. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortEdit.tsx:488-509,824-870`; ours `F/cohorts/new-cohort-page.tsx:20-23,96; F/cohorts/csv-field.tsx`

### 81. Static cohort from criteria

- **In PostHog:** Choose “static, from criteria”: a snapshot in one step.
- **Here:** Create a dynamic cohort, wait, copy it as static, delete the first.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortEdit.tsx:704-797`; ours `F/cohorts/new-cohort-page.tsx:20-23`

### 82. Leave out test users in a cohort

- **In PostHog:** A switch above the criteria.
- **Here:** The value of a copied cohort is kept, but nothing shows or changes it.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortEdit.tsx:928-937`; ours `F/cohorts/criteria.ts:76 (only hit)`

### 83. “Used in” leads there

- **In PostHog:** Links to the insights, flags and others that use it.
- **Here:** Names as plain text.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortEdit.tsx:752-758; CohortUsedInList.tsx:28`; ours `F/cohorts/cohort-page.tsx:371-407`

### 84. Persons of a cohort

- **In PostHog:** The full table: search, filters, columns, export.
- **Here:** Fixed table with pages.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortEdit.tsx:978-1010`; ours `F/cohorts/cohort-page.tsx:250-335`

### 85. Remove a person from a static cohort

- **In PostHog:** Asks first.
- **Here:** Removed at the first click, without a question or undo.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/RemovePersonFromCohortButton.tsx:35`; ours `F/cohorts/cohort-page.tsx:283-291`

### 86. Duplicate a group of criteria

- **In PostHog:** A button on each group.
- **Here:** None.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortFilters/CohortCriteriaGroups.tsx:54-57`; ours `F/cohorts/criteria-editor.tsx (no such button found)`

### 87. History of calculations

- **In PostHog:** A page of its own.
- **Here:** On the page of the cohort.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/CohortCalculationHistory.tsx`; ours `F/cohorts/cohort-page.tsx:336-368`


## Actions

### 88. Undo after deleting

- **In PostHog:** Deleting an action, cohort or collection shows a message with “Undo”. A deleted cohort can also be restored on its page.
- **Here:** A question before, then it is gone. No undo, and the pages of deleted ones offer no way back.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S for actions and probably cohorts; playlists backend too. **NEW**
- **Evidence:** PostHog `products/actions/frontend/utils/deleteAction.tsx:38-72; frontend/src/models/cohortsModel.ts:388-400; SR/playlist/playlistUtils.ts:143-155; frontend/src/scenes/cohorts/CohortEdit.tsx:282-299`; ours `F/actions/actions-page.tsx:30-37,180-190; F/cohorts/cohort-page.tsx:50-58; F/replay/playlist-page.tsx:50-58`

### 89. What uses an action, before you delete it

- **In PostHog:** It counts insights, cohorts and others that use it, and the page lists them.
- **Here:** A general warning without names or number.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `products/actions/frontend/utils/deleteAction.tsx:38-72; products/actions/frontend/components/QuillActionReferences.tsx`; ours `F/actions/actions-page.tsx:180-190`

### 90. From an action to recordings and an insight

- **In PostHog:** Row menu: view recordings, try out in insights. Also on the page.
- **Here:** Neither. Replay also cannot filter by action.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** S for the insight; recordings backend too. **NEW**
- **Evidence:** PostHog `products/actions/frontend/components/QuillActionRowMenu.tsx:59-83; products/actions/frontend/pages/ActionEdit.tsx:229-257`; ours `F/actions/actions-page.tsx:112-122; F/replay/filter-form.tsx:78-90`

### 91. Delete and duplicate on the page of an action

- **In PostHog:** Delete is in the panel of the page.
- **Here:** Only in the list; the page has Pin and Save.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `products/actions/frontend/pages/ActionEdit.tsx:272-293`; ours `F/actions/action-page.tsx:165-178`

### 92. Tags and filters of actions

- **In PostHog:** Tags on actions; filter the list by tag and creator.
- **Here:** No tags, search only.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S/M, backend too. **NEW**
- **Evidence:** PostHog `products/actions/frontend/pages/ActionEdit.tsx:213-220; products/actions/frontend/components/QuillActionsFilterMenu.tsx`; ours `F/actions/actions-page.tsx:51-160`

### 93. Send an action to Slack or a webhook from its page

- **In PostHog:** Destinations of the action are listed and created there.
- **Here:** Make a destination on its own page and choose the action.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S/M, frontend only. **NEW**
- **Evidence:** PostHog `products/actions/frontend/components/ActionHogFunctions.tsx:15-27`; ours `F/actions/action-page.tsx:59-91`

### 94. Matching events of an action

- **In PostHog:** Shown at once for the last 24 hours, also for match groups that are not saved yet, as a full table with details.
- **Here:** Press “Show events”; 7 days, with the number that match, also before saving. After each change press again. Rows do not open.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `products/actions/frontend/pages/ActionEdit.tsx:518-545`; ours `F/actions/matching-events.tsx:34-75`

### 95. Duplicate an action

- **In PostHog:** Opens a filled form; nothing is stored until you save.
- **Here:** A copy is stored at once and opened.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `products/actions/frontend/components/QuillActionRowMenu.tsx:64`; ours `F/actions/actions-page.tsx:42-49`


## Data management

### 96. Page of an event or property

- **In PostHog:** Each has its own page: description, first and last seen, use in queries, recent events, properties, link to recordings.
- **Here:** A panel to edit it. No recent events, no properties of the event, no link onwards.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/definition/DefinitionView.tsx:146-460`; ours `F/definitions/definition-panel.tsx:64-147`

### 97. Link to a definition

- **In PostHog:** The page has an address to share.
- **Here:** The open panel is not in the address, and old PostHog links to one event end at the list.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/events/EventDefinitionsTable.tsx:78`; ours `F/definitions/events-page.tsx:43; F/definitions/redirects.ts:5`

### 98. Properties of an event

- **In PostHog:** Open the row in the list to see its properties, with examples.
- **Here:** Nowhere. Open the explorer and look at single events.
- **Kind:** MISSING. **Noticed:** MEDIUM. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/events/EventDefinitionsTable.tsx:288-298`; ours `F/definitions/events-page.tsx:46-60`

### 99. Recordings with an event, from the list

- **In PostHog:** A button in each row.
- **Here:** Open Replay, Filters, choose the event, Apply.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/events/EventDefinitionsTable.tsx:119-145`; ours `F/definitions/events-page.tsx:46-60`

### 100. Change several definitions

- **In PostHog:** Select rows: change tags, verify or unverify (verify needs a paid licence at PostHog).
- **Here:** One at a time, in the panel.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** M, backend too. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/events/EventDefinitionsTable.tsx:299-390`; ours `F/definitions/events-page.tsx:79-95`

### 101. Filter by tag, sort

- **In PostHog:** Filter by tags; sort by name and last seen.
- **Here:** No filter by tag, though tags are shown. No sorting.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, backend too. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/events/EventDefinitionsTable.tsx:83-92,208-217`; ours `F/definitions/events-page.tsx:19-24,46-60`

### 102. Create an event before it was sent

- **In PostHog:** “Create event”.
- **Here:** Appears only after the first event.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S/M, backend too. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/events/EventDefinitionsTable.tsx:246-257`; ours `F/definitions/events-page.tsx:61-99`

### 103. Tags are chosen, not typed

- **In PostHog:** Pick from existing tags.
- **Here:** A text field with commas, so spellings drift apart.
- **Kind:** DIFFERENT FLOW. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/definition/DefinitionEdit.tsx:195-205`; ours `F/definitions/definition-panel.tsx:105,119`

### 104. Edit a definition

- **In PostHog:** List, page, Edit, another page, Save.
- **Here:** List, panel, Save; the list stays. Tags, verified and hidden need no licence.
- **Kind:** BETTER HERE. **Noticed:** LOW. **Effort:** –. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/data-management/definition/DefinitionView.tsx:210-216`; ours `F/definitions/definition-panel.tsx:64-147`

### 105. Stop storing an event

- **In PostHog:** When deleting an event, choose “delete and stop ingesting” (paid licence at PostHog).
- **Here:** Not possible in the app; use `before_send`.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** M, backend too. **KNOWN**
- **Evidence:** PostHog `frontend/src/scenes/data-management/definition/DefinitionView.tsx:218-267`; ours `docs/differences.md:88`


## Everywhere in this area

### 106. Key for “new” and “filter” on lists

- **In PostHog:** Lists of cohorts, actions and recordings have keys for new and filter.
- **Here:** Only Ctrl+K for the whole app.
- **Kind:** MISSING. **Noticed:** LOW. **Effort:** S, frontend only. **NEW**
- **Evidence:** PostHog `frontend/src/scenes/cohorts/Cohorts.tsx:225,299; SR/SessionRecordings.tsx:125; products/actions/frontend/components/NewActionButton.tsx:25`; ours `web/src/app/shell.tsx:38-45`

### 107. Recording of a person behind a number in an insight

- **In PostHog:** The list of persons has a button to the recording that fits.
- **Here:** A link to the tab with all recordings of the person; find the right one yourself.
- **Kind:** DIFFERENT FLOW. **Noticed:** MEDIUM. **Effort:** M, backend too. **KNOWN**
- **Evidence:** PostHog `frontend/src/scenes/trends/persons-modal/PersonsModal.tsx; QuillViewRecordingButton.tsx`; ours `F/insights/persons-panel.tsx:129-140; docs/differences.md:103`


## The same, or close enough

- Replay: range of 3 days and the default for test users of the project; more rows load while scrolling; link with `?t=` to a moment; share switch on and off; delete with a question; Space and F; skipping inactivity is on; the list follows the player; search in the events of a recording.
- Events: choice of columns with SQL expressions and their order; filter by event or action, properties, test users; more rows while scrolling; sorting on the server; pause and clear live events.
- Persons: search, property filters, CSV; set and remove a property; split IDs; delete with events; cohorts and flags of the person; address by distinct ID.
- Groups: search, change properties, list of related people.
- Cohorts: all kinds of criteria (did, did not, how often, first time, sequence, regularly, stopped, returned, in a cohort, property) with groups of “and” and “or”; CSV with a warning for unknown IDs; export; warning before leaving without saving.
- Actions: match groups with event, text, link, selector, address and properties; pin; duplicate; warning before leaving without saving.
- Definitions: description, tags, verified, hidden, type of a property, delete; properties of events, persons, sessions and groups; ingestion warnings exist in both.

## Not settled

- PostHog has code for loading new events by itself in the explorer, but no control that turns it on was found, so it is not listed.
- PostHog parts behind flags were left out: replay triggers version 2 (listed as 44 only because it is KNOWN), matching by event scope, negative event filters, SQL filters in replay, logs of the backend in the player, thumbnails on the timeline, sessions of the person in the player, scene menu bar, use of definitions in queries, bulk hide, tag page, property groups, core events, profile tabs of persons and groups, push notifications, number of matching live events.
- Whether clips, pictures and MP4 (28) work on a self-hosted PostHog. They need its export worker.
- “Load recording file” needs a licence feature and was not counted.
- The “Emails” tab of a person belongs to workflows, which do not exist here, and was not counted.
- PostHog has more in Data management that is another area here or not built: annotations, SQL variables, revenue, managed views, history of changes.
- Whether undo for cohorts needs the backend here. The API was not read for it.
- Behaviour that only shows in use, such as keys in full screen, phones, sound in recordings, and playing in a tab in the background, was not tried.
- Ingestion warnings were only checked for existence, not flow by flow. The replay settings of PostHog were read by their controls, not line by line. Heatmaps, toolbar and notebooks are KNOWN as not built and are not in this area.
