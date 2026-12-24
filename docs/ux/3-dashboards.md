# UX differences 3: dashboards, annotations, alerts, subscriptions, web analytics

Compared on 2026-12-24 by reading code only. Nothing was built, run, tested or clicked. Reference: PostHog, commit of 2026-12-09, without its `ee/` folder.

Order inside a part is by topic, not by weight. Effort is a guess from reading: S = small, M = medium, L = large.

## Counts

| Kind | HIGH | MEDIUM | LOW | All |
|---|---|---|---|---|
| MISSING | 10 | 22 | 22 | 54 |
| DIFFERENT FLOW | 5 | 12 | 21 | 38 |
| DIFFERENT DEFAULT | 0 | 1 | 0 | 1 |
| BETTER HERE | 0 | 0 | 11 | 11 |
| All | 15 | 35 | 54 | 104 |

## Short names in the evidence

Ours, in `C:\Users\user\.t3\projects\re-posthog\web\src`: `DB` = features/dashboards, `AL` = features/alerts, `AN` = features/annotations, `WA` = features/web-analytics. `app`, `charts`, `components` are folders of `web/src`; `docs` is that of the repo.

PostHog, in `C:\Users\user\rewrite\ref\posthog`: `PD` = products/dashboards/frontend, `DL` = frontend/src/scenes/dashboard/dashboardLogic.tsx, `IC` = frontend/src/lib/components/Cards/InsightCard, `FWA` = frontend/src/scenes/web-analytics.

A file without a line means that the flow is spread over the file.

## Dashboard: layout and tiles

### 1. Tiles move and resize at any time and save themselves

- **In PostHog:** Drag a tile by its card, or pull its bottom, left, right or bottom corners. The layout saves by itself; you are only warned if you leave while it is saving.
- **Here:** Press "Arrange", drag by the title only, resize only at the bottom right corner, press "Save layout" (or Cancel). Leaving asks about unsaved changes.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `DL:4011-4018, 7010-7066, 7791-7795; PD/DashboardItems.tsx:413-459`; ours `DB/dashboard-page.tsx:237-241, 328-339, 370; DB/grid.tsx:36-46`

### 2. Undo and redo of layout changes

- **In PostHog:** Ctrl/Cmd+Z and Ctrl/Cmd+Shift+Z, and an Undo button in the header.
- **Here:** None. "Cancel" throws away the whole arranging session; after saving there is no way back.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `PD/DashboardItems.tsx:299-318; PD/DashboardLayoutUndoButton.tsx`; ours `DB/dashboard-page.tsx:237-241 (no undo found in DB)`

### 3. Removing a tile: undo instead of a question

- **In PostHog:** Tile menu > Remove. It is gone at once; a message offers Undo and "Delete insight everywhere".
- **Here:** Tile menu > Remove from dashboard > confirm in a dialog. No undo, no way to delete the insight from there.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** S, frontend; backend part not checked
- **Evidence:** PostHog `DL:5600-5735`; ours `DB/dashboard-page.tsx:560-572`

### 4. Tile menu lacks View and Edit

- **In PostHog:** Tile menu > View or Edit opens the insight, Edit directly in the editor.
- **Here:** Click the title, then find Edit on the insight page.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `IC/InsightCardMoreButtons.tsx; IC/InsightMeta.tsx:514-621`; ours `DB/tile-menu.tsx:64-119; DB/insight-tile.tsx:60-70`

### 5. Rename an insight from its tile

- **In PostHog:** Tile menu > Rename; name and description can also be edited in the info popover.
- **Here:** Open the insight page and edit it there.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `IC/InsightCardMoreButtons.tsx; IC/InsightMeta.tsx:514-621`; ours `DB/tile-menu.tsx:64-119`

### 6. Duplicate a tile

- **In PostHog:** Tile menu > Duplicate, for insights and for text tiles.
- **Here:** Not in the menu. "Copy to another dashboard" does not make a second one here.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend; backend part not checked
- **Evidence:** PostHog `IC/InsightCardMoreButtons.tsx; PD/components/DashboardTextItem/DashboardTextItem.tsx:103-147`; ours `DB/tile-menu.tsx:64-119`

### 7. Own filters for one tile ("Set override")

- **In PostHog:** Tile menu > Set override: dates, interval, properties, test accounts, breakdown, or ignore the dashboard.
- **Here:** Only an on/off item "Ignore the dashboard's filters". Other values that were copied in are kept but cannot be changed.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend; the tile already stores the overrides
- **Evidence:** PostHog `PD/TileFiltersOverride.tsx; DL:7547-7588`; ours `DB/tile-menu.tsx:72-82`

### 8. Download a tile or copy it as a picture

- **In PostHog:** Tile menu > Export (PNG, CSV, XLSX), Copy as PNG, copy CSV.
- **Here:** Open the insight, download there.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend for CSV and PNG
- **Evidence:** PostHog `IC/InsightCardMoreButtons.tsx`; ours `DB/tile-menu.tsx:64-119`

### 9. Alerts of a tile

- **In PostHog:** Tile menu > Alerts opens the list and "New alert" for that insight, on the dashboard.
- **Here:** The bell of the dashboard asks which insight, or open the insight and use its bell.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `IC/InsightCardMoreButtons.tsx`; ours `AL/messages-menu.tsx; DB/tile-menu.tsx:64-119`

### 10. Display options on the tile

- **In PostHog:** Tile menu > Display options changes legend, values and such without opening the insight.
- **Here:** Open the insight, edit, save.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `IC/DashboardInsightDisplayOptionsMenu.tsx`; ours `DB/tile-menu.tsx:64-119`

### 11. Info popover of a tile

- **In PostHog:** An info button shows what the insight measures, its filters and who made it.
- **Here:** Description can be shown on the tile; the definition is only on the insight page.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `IC/CompactInfoPopover.tsx; IC/InsightDetails.tsx`; ours `DB/insight-tile.tsx:60-94`

### 12. Zoom by dragging over a chart

- **In PostHog:** Drag over a time range in any chart; the whole dashboard takes that date range. Skipped for tiles with dates of their own.
- **Here:** Dragging does nothing. Pick dates in the filter row.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `PD/components/DashboardInsightTile.tsx:140-166`; ours `charts/ui/Plot.tsx:114 (only arrow keys); no brush or zoom in charts/`

### 13. Right-click a result

- **In PostHog:** Right-click a point or row: filter the dashboard by this result, view people, view recordings, open in the SQL editor. A bar shows the active result filter.
- **Here:** Right-click shows the menu of the browser. Left click opens the people panel. No "filter by this".
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** L, frontend; backend part not checked
- **Evidence:** PostHog `PD/components/DashboardInsightResultMenu.tsx:107-118; PD/components/DashboardInsightResultMenuPopover.tsx:38-167`; ours `no onContextMenu in web/src; DB/insight-tile.tsx:92-94`

### 14. Spacing and packing of tiles

- **In PostHog:** Customize > tile density, and whether tiles close gaps.
- **Here:** No such settings.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `PD/components/DashboardCustomizeMenu/DashboardCustomizeMenu.tsx:57-122`; ours `DB/dashboard-page.tsx:287-324`

### 15. Resize and order by menu

- **In PostHog:** Only with the mouse.
- **Here:** While arranging, the tile menu has Move earlier/later, Wider, Narrower, Taller, Shorter; works with the keyboard.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `PD/DashboardItems.tsx:413-459`; ours `DB/tile-menu.tsx:52-61`

### 16. Move and copy: submenu and way to the result

- **In PostHog:** Tile menu > Move to / Copy to opens a submenu with dashboards.
- **Here:** Opens a dialog with a search field; the message afterwards has no link to the other dashboard.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `IC/InsightCardMoreButtons.tsx`; ours `DB/dialogs.tsx:471-492; DB/dashboard-page.tsx:182-186`

### 17. Text tile editor

- **In PostHog:** A rich editor: formatting is visible while typing.
- **Here:** Plain text field for markdown, no preview.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `frontend/src/lib/components/Cards/TextCard/TextCardMarkdownEditor.tsx:14-33`; ours `DB/dialogs.tsx:205-220`

### 18. Image tile

- **In PostHog:** Add > Image.
- **Here:** No image in the Add menu; possible only as markdown with an address.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend and backend
- **Evidence:** PostHog `PD/dashboardAddTileOptions.ts:67`; ours `DB/dashboard-page.tsx:340-360`

### 19. Adding several widgets

- **In PostHog:** Pick several widget types, add them together.
- **Here:** One widget at a time in a form.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/widgets/AddWidgetModal.tsx:91-104`; ours `DB/dashboard-page.tsx:500-510`

### 20. Groups of tiles

- **In PostHog:** Sections or tabs are still behind a feature flag. With it: drag tiles and groups between groups, "add tile" and copy in the menu of a group, the open tab in the address.
- **Here:** Groups work for everybody. Tiles change group only by menu, groups cannot be copied, and the open tab is not in the address.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend, to match the rest
- **Evidence:** PostHog `DL:4405, 7592-7598; PD/DashboardItems.tsx:431-440`; ours `DB/grouped-grid.tsx:84-113; DB/tile-menu.tsx:83-94`

## Dashboard: adding insights

### 21. Create an insight from the dashboard

- **In PostHog:** Add > Charts: buttons for Trend, Funnel, Retention and more. The new insight lands on this dashboard.
- **Here:** Add > Insight only lists saved ones. If there is none: "Make one under Insights first, then add it here". So: leave, create, save, come back, add.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `PD/components/AddInsightToDashboardModal/AddInsightToDashboardModal.tsx`; ours `DB/dialogs.tsx:411-459`

### 22. New tile comes into view

- **In PostHog:** The page scrolls to a tile that was just added.
- **Here:** The dialog stays open with a message; the tile is at the end of the page.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/DashboardItems.tsx:266-285`; ours `DB/dashboard-page.tsx:469-475`

## Dashboard: header

### 23. Edit name and description in place

- **In PostHog:** Click the title or description, type, click elsewhere. It is saved, with undo.
- **Here:** More > Name, description and tags > dialog > Save.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `frontend/src/scenes/dashboard/DashboardHeader.tsx:85-102`; ours `DB/dashboard-page.tsx:287-324; DB/dialogs.tsx:166-194`

### 24. Tags: pick instead of type

- **In PostHog:** Tags are edited in the side panel, one by one, with those that exist.
- **Here:** A text field with commas; a typing mistake makes a new tag.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/DashboardScenePanel.tsx`; ours `DB/dialogs.tsx:166-194`

### 25. Download the dashboard as PNG or PDF

- **In PostHog:** Side panel > Export > PNG or PDF.
- **Here:** Not there. Print from the browser.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** KNOWN in part (row on pictures in subscriptions, docs/differences.md:140)
- **Effort to match:** L, backend too, or a picture made in the browser
- **Evidence:** PostHog `PD/DashboardScenePanel.tsx`; ours `DB/dashboard-page.tsx:287-324`

### 26. Keyboard shortcuts of the dashboard

- **In PostHog:** Shortcuts for refresh, filters, adding and so on, with a popover that lists them.
- **Here:** None. The only shortcut of the app is Ctrl/Cmd+K.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `PD/DashboardShortcuts.tsx:26-53`; ours `app/shell.tsx:38-46`

### 27. Save as template

- **In PostHog:** A form for name, description, tags and variables first.
- **Here:** One click saves it under the name of the dashboard.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `PD/DashboardScenePanel.tsx`; ours `DB/dashboard-page.tsx:196-203, 317`

### 28. Make a notebook from a dashboard, copy to another project

- **In PostHog:** Both in the side panel.
- **Here:** Neither.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** KNOWN for notebooks (docs/differences.md:196), NEW for the copy
- **Effort to match:** L, frontend and backend
- **Evidence:** PostHog `PD/DashboardScenePanel.tsx`; ours `DB/dashboard-page.tsx:287-324`

### 29. Links to a part of a dashboard

- **In PostHog:** Addresses open the share dialog, subscriptions, one tile, the form for a new tile, or mark an insight.
- **Here:** Those addresses open the dashboard, the rest is dropped. Old links from chats and mails lose their target.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `DL:7829-7880`; ours `DB/redirects.ts`

### 30. Alerts and subscriptions of a dashboard

- **In PostHog:** "Subscribe" button with the number of subscriptions, list and form open over the dashboard.
- **Here:** Bell menu: New alert, New subscription, or go to the list page, filtered. The bell shows no number.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/DashboardHeaderActions.tsx:174-190`; ours `AL/messages-menu.tsx; DB/dashboard-page.tsx:286`

### 31. Sharing is visible from outside the dialog

- **In PostHog:** The Share button says "Sharing" while the dashboard is public.
- **Here:** The button always says the same; the list has a "Shared" badge.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/DashboardHeaderActions.tsx:174-190`; ours `DB/dashboard-page.tsx:287-339; DB/dashboards-page.tsx:113-165`

## Dashboard: filters and refresh

### 32. Back button undoes a filter

- **In PostHog:** A changed filter is a step in the history: Back brings the settings of before, Forward the later ones.
- **Here:** Filters replace the address. Back leaves the dashboard and the filters are gone.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `DL:7797-7850`; ours `DB/dashboard-page.tsx:114-115`

### 33. Interval for the whole dashboard

- **In PostHog:** "Grouped by" hour, day, week or month in the filter row, for all tiles.
- **Here:** Not there. Change each insight.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `PD/DashboardEditBar.tsx:72-101`; ours `DB/filter-bar.tsx; DB/dashboard-page.tsx:384-393`

### 34. Comparison and test users for the whole dashboard

- **In PostHog:** "..." in the filter row: inherit, leave out or include test accounts; override the comparison.
- **Here:** Not there. Change each insight.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `PD/DashboardEditBarAdvancedFilters.tsx`; ours `DB/filter-bar.tsx; DB/dashboard-page.tsx:384-393`

### 35. Which filters are not saved

- **In PostHog:** "N unsaved" with a list of what changed, Discard, Save filters.
- **Here:** Banner "Only you see these filters" with Reset and Save for everybody; does not say which. Clearer in words, less detail.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/dashboardSettings/DashboardUnsavedChangesIndicator.tsx`; ours `DB/dashboard-page.tsx:395-411`

### 36. Preview on very large dashboards

- **In PostHog:** From 35 insight tiles on, filters wait for a "Preview" click.
- **Here:** They always apply at once.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `DL:4042; frontend/src/scenes/dashboard/dashboardUtils.ts:217`; ours `DB/dashboard-page.tsx:110-115`

### 37. Dates with a time of day

- **In PostHog:** The date picker can take a time, and exact dates.
- **Here:** Days only. A range in hours only counted back from now.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `PD/DashboardEditBar.tsx:71-291`; ours `components/date-range-picker.tsx:35-60`

### 38. Auto refresh is remembered

- **In PostHog:** Turn it on once: this browser keeps it for dashboards.
- **Here:** It is in the address. Opened from the list, it is off again.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `DL:3678-3688`; ours `DB/dashboard-page.tsx:95-101, 269-275`

### 39. Shorter auto refresh

- **In PostHog:** 15, 30 or 60 minutes.
- **Here:** 1, 5, 15 or 60 minutes (no 30), and a link can carry the choice, e.g. for a wall screen.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `PD/DashboardReloadAction.tsx; frontend/src/lib/components/DashboardRefreshButton/autoRefreshIntervalOptions.ts`; ours `DB/dashboard-page.tsx:95-101`

### 40. Order in which tiles fill

- **In PostHog:** Tiles load many at a time.
- **Here:** Two queries at a time (four refreshes are asked for at once), only for tiles that were scrolled into view.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** KNOWN (docs/differences.md:35, 90)
- **Effort to match:** L, backend, on purpose for small servers
- **Evidence:** PostHog `PD/DashboardReloadAction.tsx`; ours `DB/insight-tile.tsx:157-186`

### 41. Progress and stop of "Refresh all"

- **In PostHog:** The button shows how many tiles are done and when it was last refreshed, and can stop all.
- **Here:** Refresh all in the header; age and Stop are on each tile.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/DashboardReloadAction.tsx`; ours `DB/dashboard-page.tsx:269-286; DB/insight-tile.tsx:71-90`

## Dashboard: list and creation

### 42. Filters of the list

- **In PostHog:** Tabs All and My dashboards; filters Pinned, Shared, Tags, Created by, folder.
- **Here:** Search box only (it also finds tags).
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `frontend/src/scenes/dashboard/dashboards/dashboardsLogic.ts:336-365, 573-745`; ours `DB/dashboards-page.tsx:79-85`

### 43. The list remembers search, filters and sorting

- **In PostHog:** Kept per person in the browser and in the address.
- **Here:** Search in the address only; sorting starts anew each time.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `frontend/src/scenes/dashboard/dashboards/dashboardsLogic.ts:338-340, 573-745`; ours `DB/dashboards-page.tsx:29`

### 44. Pin with one click

- **In PostHog:** A pin in each row.
- **Here:** Row menu > Pin.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/dashboards/DashboardsTable.tsx:112`; ours `DB/dashboards-page.tsx:172-186`

### 45. What a row shows

- **In PostHog:** Description under the name, created at, last viewed by you; a click on a tag filters by it.
- **Here:** Name, tags (not clickable), created by, last opened.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/dashboards/DashboardsTable.tsx:126-251`; ours `DB/dashboards-page.tsx:113-165`

### 46. Tag or move many dashboards

- **In PostHog:** Select rows > Update tags, Move to folder, Delete.
- **Here:** Select rows > Delete.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, tags frontend; folders are missing in the app
- **Evidence:** PostHog `PD/dashboards/DashboardsTable.tsx:49-64, 350-419`; ours `DB/dashboards-page.tsx:87-98`

### 47. Home page: mine or everybody's

- **In PostHog:** "Set as my homepage" in the row menu changes it for you.
- **Here:** "Show on the home page" changes it for the whole project.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend and backend
- **Evidence:** PostHog `PD/dashboards/DashboardsTable.tsx:251-334`; ours `DB/dashboard-page.tsx:287-324; DB/home-page.tsx`

### 48. New dashboard with one click

- **In PostHog:** "Start from scratch" creates and opens it; the name can come later. A template also creates at once.
- **Here:** Dialog: choose, type a name (required), Create.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `frontend/src/scenes/dashboard/NewDashboardModal.tsx; PD/dashboards/templates/DashboardTemplateChooser.tsx`; ours `DB/dialogs.tsx:62-127`

### 49. Events for a template

- **In PostHog:** Pick events from a list that searches the events of the project.
- **Here:** Type the name of the event; no list, no check.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `PD/dashboards/templates/DashboardTemplateChooser.tsx`; ours `DB/dialogs.tsx:101-109`

### 50. Manage templates

- **In PostHog:** Page with all templates: search, edit, delete, who sees them, copy to a project.
- **Here:** Templates can be saved and used, there is no page for them.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `PD/dashboards/templates/DashboardTemplatesTable.tsx`; ours `DB/dialogs.tsx:62-127`

### 51. Name of a copy

- **In PostHog:** Duplicate does not ask for a name.
- **Here:** Asks, with "(copy)" filled in.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `PD/duplicateDashboardLogic.ts:17-22`; ours `DB/dialogs.tsx:129-153`

### 52. Bringing back deleted dashboards

- **In PostHog:** Undo in the message after deleting.
- **Here:** The same, plus a "Recently deleted" list for 24 hours.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `PD/dashboards/DashboardsTable.tsx:334`; ours `DB/dialogs.tsx:282-323; DB/dashboard-page.tsx:176`

## Dashboard: sharing

### 53. Preview and size of the embed

- **In PostHog:** Dialog shows a preview; width and height of the embed can be set.
- **Here:** Link and embed code to copy, neither preview nor size.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `frontend/src/lib/components/Sharing/SharingModal.tsx:124-210`; ours `DB/sharing-dialog.tsx`

### 54. Passwords and a new link

- **In PostHog:** Password is a paid extra behind a flag; no way seen to replace a leaked link except switching off.
- **Here:** Passwords for everybody, and "Make a new link".
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `frontend/src/lib/components/Sharing/SharingModal.tsx:286-306`; ours `DB/sharing-dialog.tsx`

## Annotations

### 55. Add an annotation on the chart

- **In PostHog:** Hover or click a date below the chart > popover > Add annotation. The date is filled in.
- **Here:** Leave the chart, open Annotations, New annotation, type date and time.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `frontend/src/lib/components/AnnotationsOverlay/AnnotationsOverlay.tsx; products/annotations/frontend/components/AnnotationModal.tsx`; ours `AN/on-charts.ts; AN/annotations-page.tsx:203-252`

### 56. Read, change and delete on the chart

- **In PostHog:** Click the mark: all notes of that period with who and when, Edit, Delete.
- **Here:** Hover shows the text only.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `frontend/src/lib/components/AnnotationsOverlay/AnnotationsOverlay.tsx`; ours `charts/series/SeriesChart.tsx:495`

### 57. Annotation for one insight or dashboard

- **In PostHog:** Scope: this insight, this dashboard, project, organization.
- **Here:** New ones only for project or organization; copied ones of the other kinds are shown.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend; backend part not checked
- **Evidence:** PostHog `products/annotations/frontend/components/AnnotationModal.tsx`; ours `AN/annotations-page.tsx:203-252`

### 58. Undo after deleting an annotation

- **In PostHog:** Deleted at once, message with Undo.
- **Here:** Confirm in a dialog, no undo.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend; backend part not checked
- **Evidence:** PostHog `frontend/src/models/annotationsModel.ts:188-196`; ours `AN/annotations-page.tsx`

### 59. Small things of form and list

- **In PostHog:** Emoji, Ctrl/Cmd+Enter to save, link per annotation, sortable columns, created at.
- **Here:** None of these.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend; emoji needs the backend
- **Evidence:** PostHog `products/annotations/frontend/components/AnnotationModal.tsx; products/annotations/frontend/pages/Annotations.tsx`; ours `AN/annotations-page.tsx`

### 60. Search in annotations

- **In PostHog:** Filter by scope only.
- **Here:** Text search and scope filter, both in the address.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `products/annotations/frontend/pages/Annotations.tsx`; ours `AN/annotations-page.tsx`

## Alerts

### 61. See what an alert would have done

- **In PostHog:** A card next to the form shows a preview of the alert while you fill it in. For anomaly detectors, a button simulates the rule on past data.
- **Here:** No preview. Save, then wait or "Send a test" (tests only the message).
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** L, frontend and backend for the simulation; the limit line on a chart is frontend only
- **Evidence:** PostHog `products/alerts/frontend/views/EditAlertModal.tsx:496; products/alerts/frontend/components/AlertDefinitionSection.tsx:233-240`; ours `AL/alert-form.tsx`

### 62. Choose the series by name

- **In PostHog:** List with the names of the series.
- **Here:** A number field: which series, counted.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `products/alerts/frontend/views/EditAlertModal/buildWizardSteps.tsx:32-75`; ours `AL/alert-form.tsx:163-173`

### 63. Column of an SQL alert

- **In PostHog:** Choose from the columns of the result.
- **Here:** Type the name of the column.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `products/alerts/frontend/views/EditAlertModal/buildWizardSteps.tsx:32-75`; ours `AL/alert-form.tsx`

### 64. Form in steps

- **In PostHog:** Four steps: Monitor, Schedule, Notify, Review.
- **Here:** One long form. Fewer clicks, but all at once.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `products/alerts/frontend/views/EditAlertModal/buildWizardSteps.tsx:32-75`; ours `AL/alert-form.tsx`

### 65. Slack or webhook while creating

- **In PostHog:** A Notify step in the same form. The part for Slack and webhook depends on a flag (ALERTS_INLINE_NOTIFICATIONS), so official users may see less.
- **Here:** E-mail in the form; other destinations only after saving, in the details.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `products/alerts/frontend/views/EditAlertModal/buildWizardSteps.tsx:32-75`; ours `AL/alert-details.tsx:206-283`

### 66. Switch on or off in the list; row menu

- **In PostHog:** Switch in each row; menu with Test delivery and Delete.
- **Here:** Open the alert, then switch, test or delete.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `products/alerts/frontend/views/InsightAlerts.tsx:71-264`; ours `AL/alerts-page.tsx; AL/alert-details.tsx`

### 67. Search, filter and sort alerts

- **In PostHog:** Search by name, filter by creator, sort; firing ones first.
- **Here:** Filter only by insight or dashboard, from a link.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `products/alerts/frontend/components/AlertsFiltersBar.tsx`; ours `AL/alerts-page.tsx`

### 68. Quiet times

- **In PostHog:** Several windows and a ready one for the night; minute of the hour for the check.
- **Here:** One window; a start time.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend and backend
- **Evidence:** PostHog `products/alerts/frontend/views/EditAlertModal/buildWizardSteps.tsx:32-75`; ours `AL/alert-form.tsx`

### 69. Snooze

- **In PostHog:** Only while the alert fires; pick a time.
- **Here:** At any time, for 1 hour, 4 hours, 1 day or 1 week.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `products/alerts/frontend/views/EditAlertModal/AlertLeadingActions.tsx:67-74; products/alerts/frontend/components/SnoozeButton.tsx`; ours `AL/alert-details.tsx`

### 70. Start an alert from the alerts page

- **In PostHog:** Not possible for insights: go to the insight.
- **Here:** "New alert" on the page, choose the insight there.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** nothing to do
- **Evidence:** PostHog `products/alerts/frontend/views/InsightAlerts.tsx`; ours `AL/alerts-page.tsx`

### 71. Message when an alert ends; alerts on logs

- **In PostHog:** See docs/differences.md for the rows.
- **Here:** No "back to normal" message; logs alerts are insight alerts.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** KNOWN (docs/differences.md:141, 159)
- **Effort to match:** M, frontend and backend
- **Evidence:** PostHog `not looked at again here`; ours `docs/differences.md:141, 159`

## Subscriptions

### 72. Choose people instead of typing addresses

- **In PostHog:** Pick members from a list, or type an address.
- **Here:** Text field with commas, your own address filled in.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `products/subscriptions/frontend/components/Subscriptions/SubscriptionWizard.tsx`; ours `AL/subscription-form.tsx`

### 73. Slack and Teams

- **In PostHog:** Choose a Slack channel from a list; Teams is a target too.
- **Here:** Paste the address of a Slack webhook; no Teams for subscriptions.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** KNOWN for Slack (docs/differences.md:136), NEW for Teams
- **Effort to match:** M, frontend and backend
- **Evidence:** PostHog `products/subscriptions/frontend/components/Subscriptions/utils.tsx:203-205`; ours `AL/subscription-form.tsx`

### 74. Pictures in the message

- **In PostHog:** Mails and messages have pictures of the charts.
- **Here:** Tables with numbers and a link.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** KNOWN (docs/differences.md:140)
- **Effort to match:** L, frontend and backend
- **Evidence:** PostHog `docs/differences.md:140 (behaviour of PostHog not read again in its code)`; ours `docs/differences.md:140`

### 75. Own page and tabs

- **In PostHog:** Own page with All, My, Dashboard, Insight; search, filter by channel and creator, sort; detail page with its own address.
- **Here:** Second tab on the alerts page, details in a side panel; no search or filters.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `products/subscriptions/frontend/scenes/SubscriptionsScene.tsx:118-122; SubscriptionScene.tsx`; ours `AL/alerts-page.tsx; AL/subscription-details.tsx`

### 76. Switch and menu in the row, undo

- **In PostHog:** Switch in each row; menu Edit, Test delivery, Delete with undo.
- **Here:** Open it first; delete asks, no undo.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend; backend part not checked
- **Evidence:** PostHog `products/subscriptions/frontend/scenes/SubscriptionsScene.tsx:38-84`; ours `AL/subscription-details.tsx`

### 77. A message of your own and a review

- **In PostHog:** You can add a message; four steps with a preview and a review.
- **Here:** One short form, no message, no preview. "Send one now" is on, which serves as a test.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend and backend
- **Evidence:** PostHog `products/subscriptions/frontend/components/Subscriptions/SubscriptionWizard.tsx:80-83, 778-805`; ours `AL/subscription-form.tsx`

## Web analytics: filters

### 78. Back button undoes a filter

- **In PostHog:** Each change of filter, date or tab adds a step to the history.
- **Here:** Changes replace the address; Back leaves web analytics.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsLogic.tsx:3491-3527 (actions return an address, no replace)`; ours `WA/use-search.ts:17-18`

### 79. The page remembers your settings

- **In PostHog:** Dates, filters, domain, device, comparison, conversion goal, test users, open tabs, sorting and percentile are kept per project in the browser.
- **Here:** Starts at 7 days without filters every time, unless you use a bookmark.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsLogic.tsx:929-1149; FWA/webAnalyticsFilterLogic.ts:216-355`; ours `WA/search.ts; no localStorage in WA`

### 80. Domain selector

- **In PostHog:** A list of the domains of the project in the filter row.
- **Here:** Add a property filter on the host by hand.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `FWA/WebAnalyticsFilters.tsx:215-605`; ours `WA/filter-bar.tsx:26-79`

### 81. Desktop or mobile with one click

- **In PostHog:** Device toggle, also with keys.
- **Here:** Click the row in Devices, or add a filter.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/WebAnalyticsFilters.tsx:61-90, 215-605`; ours `WA/filter-bar.tsx:26-79`

### 82. Saved filters (presets)

- **In PostHog:** Save the filters under a name, pin and reuse them.
- **Here:** Not there; a bookmark does it.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** KNOWN (docs/differences.md:144)
- **Effort to match:** M, frontend and backend
- **Evidence:** PostHog `FWA/WebAnalyticsFilters.tsx:215-605`; ours `WA/filter-bar.tsx`

### 83. Click a second value, or the same again

- **In PostHog:** A second value of the same kind is added ("Germany or France"). A click on the same value removes the filter.
- **Here:** A second value replaces the first. A click on the same value changes nothing; remove it in the filter row.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsFilterLogic.ts:222-279`; ours `WA/use-search.ts:22-25; WA/breakdown-panel.tsx:108-110`

### 84. A click goes on to the next level

- **In PostHog:** After clicking a country the panel opens regions, and so on for sources and devices.
- **Here:** The filter is set, the panel stays on the same tab with one row left.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/tiles/WebAnalyticsTile.tsx:971-1005; FWA/common.ts:421-441`; ours `WA/breakdown-panel.tsx:84-110`

### 85. Rows that do nothing when clicked

- **In PostHog:** Outbound clicks, referrer URLs, source / medium / campaign, languages and time zones set filters. Only previous pages do not.
- **Here:** None of these can be clicked, nor can previous pages.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/tiles/WebAnalyticsTile.tsx:1016-1096; FWA/common.ts:445-500`; ours `WA/breakdowns.ts:40-76`

### 86. Share and reload buttons

- **In PostHog:** A button copies the link; another reloads all tiles.
- **Here:** Copy the address of the browser, which has all filters; no button for the link.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/WebAnalyticsFilters.tsx:215-605`; ours `WA/filter-bar.tsx:26-79`

### 87. Keyboard shortcuts

- **In PostHog:** Keys for tabs, filters, desktop and mobile.
- **Here:** None.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/WebAnalyticsDashboard.tsx:871-945; FWA/WebAnalyticsFilters.tsx:61-90`; ours `app/shell.tsx:38-46`

## Web analytics: tiles

### 88. Go from a row to recordings, heatmap or errors

- **In PostHog:** Buttons in the row open recordings with the same filters, the heatmap or the errors of that page.
- **Here:** No such buttons. Go to Replay and set the filters again.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW (heatmaps KNOWN, docs/differences.md:43, 193)
- **Effort to match:** M, frontend for recordings and errors; heatmaps are missing
- **Evidence:** PostHog `FWA/tiles/WebAnalyticsTile.tsx:632-653; FWA/CrossSellButtons/ReplayButton.tsx:117-200`; ours `WA/breakdown-panel.tsx:84-160`

### 89. Recordings and errors on the overview

- **In PostHog:** A tile with five recordings for the filters (person, activity, length, play) and "View all"; a tile with errors.
- **Here:** Neither.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `FWA/tiles/WebAnalyticsRecordings.tsx:26-133; FWA/WebAnalyticsDashboard.tsx:223-579`; ours `WA/overview-page.tsx:287-306`

### 90. Open a tile as an insight

- **In PostHog:** A button opens it in the insight editor, to change, save or put on a dashboard.
- **Here:** Not there. Build it again in Insights.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsLogic.tsx:856, 1913-2892`; ours `WA/overview-page.tsx:114`

### 91. Interval of the chart

- **In PostHog:** Choose hour, day, week or month on the chart.
- **Here:** Chosen for you from the date range.
- **Kind:** MISSING. **A daily user notices:** HIGH. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/tiles/WebAnalyticsTile.tsx:801, 844; FWA/webAnalyticsLogic.tsx:1039-1044`; ours `WA/overview-page.tsx:114-135`

### 92. Download the tables

- **In PostHog:** CSV per tile, and "Export all as CSV (.zip)".
- **Here:** Not there.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/WebAnalyticsDashboard.tsx:237, 492; FWA/WebAnalyticsMenu.tsx:69-86`; ours `WA/breakdown-panel.tsx:84-160`

### 93. Table or graph

- **In PostHog:** Sources, devices and paths can be shown over time.
- **Here:** Tables only.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsLogic.tsx:1156-1163`; ours `WA/breakdown-panel.tsx`

### 94. Large view of a tile

- **In PostHog:** Opens in a dialog with dates and filters of its own and pages.
- **Here:** "Show more" makes the table five times longer in place.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `FWA/WebAnalyticsDashboard.tsx:223-579`; ours `WA/breakdown-panel.tsx:85, 154`

### 95. Numbers at the top choose the chart

- **In PostHog:** The numbers cannot be clicked; the chart has its own tabs, kept in the address.
- **Here:** Click a number and the chart below shows it. Not in the address, so a shared link shows visitors.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend, to keep it in the address
- **Evidence:** PostHog `frontend/src/queries/nodes/WebOverview/WebOverview.tsx; FWA/webAnalyticsLogic.tsx:944-957`; ours `WA/overview-page.tsx:76, 130`

### 96. Active hours by views

- **In PostHog:** Tabs: unique visitors or all views.
- **Here:** Visitors only.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsLogic.tsx:990-996`; ours `WA/overview-page.tsx:264-287`

### 97. Sorting

- **In PostHog:** One choice of sorting for all tables, kept in the browser.
- **Here:** Each table by itself, not kept.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsLogic.tsx:1005-1015; FWA/tiles/WebAnalyticsTile.tsx:503-537`; ours `WA/breakdown-panel.tsx:84`

## Web analytics: other tabs

### 98. Page reports

- **In PostHog:** A tab: choose a page or paste a URL and see its trend, time on page, entry, exit and previous pages, sources, devices, countries and top events together.
- **Here:** Not there; the old address leads to the overview. Closest: filter the overview by path.
- **Kind:** MISSING. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `FWA/PageReports.tsx:42-132; FWA/pageReportsLogic.ts:1300-1515`; ours `WA/redirects.ts; WA/layout.tsx:10-16`

### 99. Live page updates by itself

- **In PostHog:** New events arrive as a stream, plus a list of live events. Pauses in a hidden tab.
- **Here:** Asked again every 30 seconds; no list of events there.
- **Kind:** DIFFERENT FLOW. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `FWA/LiveMetricsDashboard/LiveWebAnalyticsMetrics.tsx:313-323, 483-488`; ours `WA/live-page.tsx`

### 100. Filters on the live page

- **In PostHog:** Properties, device, domain and path cleaning; cards can be put in another order.
- **Here:** None.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend only
- **Evidence:** PostHog `FWA/LiveMetricsDashboard/LiveWebAnalyticsMetrics.tsx:78-226, 512-567`; ours `WA/live-page.tsx`

### 101. Web vitals start at another percentile

- **In PostHog:** p90, kept in the browser and in the address.
- **Here:** p75 (the measure Google uses), back to p75 at each visit, not in the address. The numbers differ from PostHog at first sight.
- **Kind:** DIFFERENT DEFAULT. **A daily user notices:** MEDIUM. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `FWA/webAnalyticsLogic.tsx:1143-1149`; ours `WA/vitals-page.tsx:59, 83`

### 102. Click a path in web vitals

- **In PostHog:** Sets a filter on that page.
- **Here:** Nothing happens.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend only
- **Evidence:** PostHog `frontend/src/queries/nodes/WebVitals/WebVitalsPathBreakdown.tsx:187-193`; ours `WA/vitals-page.tsx:143`

### 103. Installation health

- **In PostHog:** A tab that checks whether events, settings and proxy are right.
- **Here:** Not there.
- **Kind:** MISSING. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** M, frontend; backend part not checked
- **Evidence:** PostHog `FWA/health/HealthStatusTab.tsx:15-103`; ours `WA/layout.tsx:10-16`

### 104. List of sessions

- **In PostHog:** Not in web analytics; under Activity.
- **Here:** A tab of web analytics with the same filters. A row opens the events; no way to its recording.
- **Kind:** BETTER HERE. **A daily user notices:** LOW. **Status:** NEW
- **Effort to match:** S, frontend, for the link to the recording
- **Evidence:** PostHog `FWA/WebAnalyticsDashboard.tsx:871-945`; ours `WA/sessions-page.tsx:50-60`

## Checked and the same (in how they work)

- Dashboard: open from the list; pin; duplicate with "copy the insights too" off by default; delete with the choice to delete its insights and undo; full screen with Esc and in the address; Add menu for insight, text, button, widget; click on a point opens the people behind it, with CSV and "save as cohort"; hide and show a description; tile colour; move and copy to another dashboard; ignore the dashboard's filters; dates, properties, one breakdown and variables above the tiles; filters apply at once and are saved separately for everybody; quick filters; auto refresh off by default; refresh one tile; share by switch, link, embed code, branding and theme.
- Annotations: list, scope filter, new, change, delete; shown on charts.
- Alerts: from an insight; rules by value or change, anomaly detectors, check interval, skip weekends, e-mail to people, Slack, Discord, Teams and webhook; test; history of checks; limits drawn on the chart; delete asks first.
- Subscriptions: from an insight or dashboard; up to six insights of a dashboard; every N days, weeks, months, years; on/off; test; history.
- Web analytics: last 7 days, compared with the period before, clean paths on, test users included by default; property filters; conversion goal; click on a row or a country filters the page; tabs of the four panels in the address; goals; retention; active hours; INP first in web vitals; session attribution; number of people online with a link to Live.

## Not settled

- **Flags.** The code does not say which flags are on for official users. Not counted as differences because they are behind a flag: dashboard colours, tile groups, focus mode and hiding tiles in web analytics, bot, AI and agent tabs, recap, content tools, live map and cities, drag to zoom in web analytics, directory of page reports, AI summaries of subscriptions. Drag to zoom on dashboards (no. 12) and the right-click menu (no. 13) have no flag in the code read.
- **Backend parts.** "backend part not checked" means that the server of ours was not read for it.
- **Sorting, pages and search inside "Add insight".** PostHog shows its saved insights table there; its details were not compared.
- **Web analytics Back button.** Taken from the code: PostHog returns the new address without "replace", which its router adds to the history. Not clicked through.
- **Subscriptions by webhook in PostHog.** Teams is a target in the code; webhook was not found in the file read.
- **Not covered:** marketing analytics, dashboards v2, customer analytics, the insight editor, shared pages in depth, the phone layout beyond the stacking of tiles, screen readers, anything in PostHog's `ee/` folder.
