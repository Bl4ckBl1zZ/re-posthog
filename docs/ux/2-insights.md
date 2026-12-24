# UX flows: insights and SQL editor

PostHog counts as the reference; known gaps from `docs/differences.md` are marked KNOWN. Read from the code only, on 2026-12-24. Nothing was built, run or tested, and nothing was opened in a browser. Only this file was written.

Paths: **W** = `re-posthog/web/src`, **FS** = `ref/posthog/frontend/src`, **PA** = `ref/posthog/products/product_analytics/frontend/insights`. `crates/` and `docs/` are in re-posthog. Effort: S = a change in one or two components, M = a new piece of interface or several places, L = a new large part (judged from reading). "Frontend only" with a remark means that the server code was seen to read the setting; it was not tried.

| Kind | HIGH | MEDIUM | LOW | All |
|---|---|---|---|---|
| MISSING | 11 | 23 | 16 | 50 |
| DIFFERENT FLOW | 4 | 13 | 13 | 30 |
| DIFFERENT DEFAULT | 1 | 1 | 3 | 5 |
| BETTER HERE | 0 | 4 | 6 | 10 |
| All | 16 | 41 | 38 | 95 |


## A. Opening, saving and leaving an insight

### 1. No separate "view" and "edit"

- **In PostHog:** Opening an insight shows the result only: title, description, date, interval and compare bar, chart, table. "Edit" opens the settings.
- **Here:** Opening an insight always shows the full editor beside the chart. A stray click changes a draft (nothing is saved until Save).
- **DIFFERENT FLOW** | HIGH | Effort: M, frontend only | NEW
- PostHog: `PA/insightScene/InsightPageHeader.tsx:210-242; FS/scenes/insights/insightSceneLogic.tsx:856`
- Ours: `W/features/insights/insight-page.tsx:288-302`

### 2. Where you land after Save

- **In PostHog:** Save goes back to the view, or to the dashboard you came from; a new insight for one dashboard also returns to that dashboard. The arrow beside Save has "Save & continue editing", "Save & add to dashboard..." and "Save as...".
- **Here:** Save stays in the editor. To get back to the dashboard you use the browser or the menu. There is one Save button; other ways are in "More".
- **DIFFERENT FLOW** | HIGH | Effort: S, frontend only | NEW
- PostHog: `PA/insightScene/InsightSaveButton.tsx:55-104; FS/scenes/insights/insightLogic.tsx:1394-1404`
- Ours: `W/features/insights/insight-page.tsx:147-178, 257-265`

### 3. Saving a new insight asks for a name first

- **In PostHog:** One click on Save. Without a name it takes a derived one, and a toast links to the list.
- **Here:** Save opens the dialog "Save insight" (name, description, tags), then a second Save. The name may stay empty.
- **DIFFERENT FLOW** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `FS/scenes/insights/insightLogic.tsx:1263-1323`
- Ours: `W/features/insights/insight-page.tsx:201, 343-352`

### 4. Name, description and tags are not edited in place

- **In PostHog:** Click the title or description on the page, type, done. It is saved at once with "Undo" in the toast. Tags are edited in the side panel.
- **Here:** More > "Name, description and tags" > dialog > Save. No undo.
- **DIFFERENT FLOW** | HIGH | Effort: M, frontend only | NEW
- PostHog: `PA/insightScene/InsightPageHeader.tsx:121-154; FS/scenes/insights/insightLogic.tsx:862-894; PA/insightScene/sidePanel/InsightPanelInfo.tsx:22`
- Ours: `W/features/insights/insight-page.tsx:234-236, 343`

### 5. Duplicate takes a dialog

- **In PostHog:** Duplicate makes the copy at once and opens it in edit mode.
- **Here:** More > Duplicate > dialog with "(copy)" already filled in > Save.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/insightScene/sidePanel/InsightPanelActions.tsx:91`
- Ours: `W/features/insights/insight-page.tsx:240-242, 355-371`

### 6. A new insight that was not saved is not offered again

- **In PostHog:** The query of an unsaved new insight is kept in the browser. Next time: "You have an unsaved insight from ...", and a draft row on top of the list with Continue and Discard.
- **Here:** The draft lives in the address only. After you leave the page (and confirm) it is gone unless you go back in the browser history.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/insights/insightDataLogic.tsx:1088-1150; PA/shared/ReloadInsight.tsx; PA/savedInsights/DraftInsightRow.tsx`
- Ours: `W/features/insights/insight-page.tsx:122-132`

### 7. A question before you lose changes

- **In PostHog:** No question was found when you leave a changed insight; only a new one is kept as a draft.
- **Here:** Leaving or closing the tab asks first. "Discard changes" is a button.
- **BETTER HERE** | MEDIUM | Effort: nothing to do | NEW
- PostHog: `no beforeUnload in FS/scenes/insights or PA`
- Ours: `W/components/unsaved-guard.tsx:7; W/features/insights/insight-page.tsx:254, 403`

### 8. Creating an insight for a dashboard

- **In PostHog:** On a dashboard "Add insight" offers a type for a new insight (or SQL). The new insight already knows its dashboard, and Save brings you back to it.
- **Here:** The dialog on a dashboard lists existing insights only and says "Make one under Insights first, then add it here." You make it, save it, go back, add it.
- **MISSING** | HIGH | Effort: M, frontend only | NEW
- PostHog: `products/dashboards/frontend/components/AddInsightToDashboardModal/addInsightToDashboardCreateOptions.ts:40,65; AddInsightToDashboardModal.tsx:87; FS/scenes/insights/insightLogic.tsx:1394`
- Ours: `W/features/dashboards/dialogs.tsx:414-450 (text :425); W/features/insights/routes.tsx (new has only type and q)`

### 9. "Add to dashboard" from an insight

- **In PostHog:** A visible button in the header. The dialog has a searchable list; Add/Remove acts at once per row, and "Add to a new dashboard" makes one.
- **Here:** More > Add to dashboards > field with several dashboards > Save. No new dashboard from there, no links to the dashboards. An unsaved new insight has no such entry.
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/insightScene/InsightPageHeader.tsx:190-201; FS/lib/components/AddToDashboard/AddToDashboardModal.tsx (footer "Add to a new dashboard")`
- Ours: `W/features/insights/insight-page.tsx:237-239; W/features/insights/dialogs.tsx:97-103`

### 10. An insight opened from a dashboard with its filters

- **In PostHog:** A banner says that dashboard filters are applied, and editing is blocked until you click "Discard overrides".
- **Here:** A banner says the same, but you can change things at once; the first change drops the dashboard filters.
- **BETTER HERE** | LOW | Effort: nothing to do | NEW
- PostHog: `PA/insightScene/InsightSceneHeader.tsx:30-60`
- Ours: `W/features/insights/insight-page.tsx:135-136, 278-287`

### 11. Alerts, subscriptions and sharing have no address of their own

- **In PostHog:** Each opens on its own address (/insights/ID/alerts, /subscriptions, /sharing), so it can be linked, and lists what exists for this insight in place.
- **Here:** The bell opens a dialog for a new one; the existing ones are on the page Alerts, filtered to this insight.
- **DIFFERENT FLOW** | LOW | Effort: M, frontend only | NEW
- PostHog: `PA/insightScene/InsightModals.tsx; FS/scenes/insights/insightSceneLogic.tsx:856`
- Ours: `W/features/alerts/messages-menu.tsx (New alert, Its alerts)`

### 12. History says which fields changed, not what

- **In PostHog:** The activity describes changes in words per part of the query.
- **Here:** History names the fields only ("query, name"). Nothing to restore, as in PostHog.
- **DIFFERENT FLOW** | LOW | Effort: M, frontend only | NEW
- PostHog: `PA/activityDescriptions.tsx`
- Ours: `W/features/insights/dialogs.tsx:117-138`


## B. New insight and the kinds

### 13. "New" goes to Trends instead of a menu

- **In PostHog:** "New" opens a menu with cards: Trends, Funnels, Retention, Paths, Stickiness, Lifecycle, SQL and ready forms (world map, table, number, pie). One click and the right editor is open.
- **Here:** "New insight" opens Trends; you then pick the kind above the chart, or the form in the chart select.
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/newInsightMenu/NewInsightMenu.tsx:110-300, 380-395`
- Ours: `W/features/insights/nav.ts:10; W/features/insights/insight-page.tsx:409-425`

### 14. SQL is not among the kinds of insight

- **In PostHog:** SQL is a card in the menu and leads into the SQL editor.
- **Here:** You have to know that SQL is a page of its own in the sidebar.
- **DIFFERENT FLOW** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `PA/newInsightMenu/newInsightsMenu.tsx:48; PA/InsightNav/insightNavLogic.tsx (setActiveView to sqlEditor)`
- Ours: `W/features/insights/insight-page.tsx:418-425 (KINDS only)`

### 15. Changing the kind carries less over

- **In PostHog:** Dates, filters, events, interval, breakdown, comparison, kind of group and shared looks move with you; what the next kind cannot use is kept for later.
- **Here:** Dates, filters and test users move, and events the first time you open a kind. Interval, breakdown, comparison and group are not taken along. Going back to a kind brings its own old settings, without the events you changed meanwhile.
- **DIFFERENT FLOW** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `PA/InsightNav/insightNavLogic.tsx (cachePropertiesFromQuery, buildCachedFields)`
- Ours: `W/features/insights/query.ts:312-330; W/features/insights/insight-page.tsx:411-417`

### 16. First period of Stickiness and Lifecycle

- **In PostHog:** No date is set, so both start with the last 7 days.
- **Here:** Both start with the last 30 days.
- **DIFFERENT DEFAULT** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/queries/nodes/InsightQuery/defaults.ts:119-160; PA/editor/filters/InsightDateFilter.tsx:77`
- Ours: `W/features/insights/query.ts:304-307`

### 17. Paths start without clean and whole addresses

- **In PostHog:** New paths use the cleaning rules of the project and show whole addresses.
- **Here:** Both switches are off, so rules made in Settings do nothing until you turn them on, and the first paths can have far more boxes.
- **DIFFERENT DEFAULT** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `FS/queries/nodes/InsightQuery/defaults.ts:95-115 (pathReplacements, showFullUrls true)`
- Ours: `W/features/insights/query.ts:302-303; path-settings.tsx:65-89`

### 18. First event is always $pageview

- **In PostHog:** The first event follows the data: $pageview if the project has it, else $screen, else all events. Paths follow as well.
- **Here:** Always $pageview. A project with apps only starts with an empty chart.
- **DIFFERENT DEFAULT** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/queries/nodes/InsightQuery/defaults.ts:18-35 (getDefaultEventName)`
- Ours: `W/features/insights/query.ts:275-276, 284-308`


## C. Events, properties and filters

### 19. Names are shown raw

- **In PostHog:** Pickers, series, filters, legends and tables say "Pageview", "Current URL", "Browser".
- **Here:** They say "$pageview", "$current_url", "$browser". No table of readable names was found in the app.
- **DIFFERENT FLOW** | HIGH | Effort: M, frontend only | NEW
- PostHog: `FS/lib/components/PropertyKeyInfo; FS/scenes/insights/filters/ActionFilter (EntityFilterInfo)`
- Ours: `W/components/series/event-picker.tsx:25,52; W/components/property-filter/key-picker.tsx:70,170-174`

### 20. Pickers have no categories, recent or pinned entries

- **In PostHog:** The picker has a category select, "Recent" and "Pinned" (kept in the browser per project), and endless lists. The categories can be docked at the side.
- **Here:** One list in groups, at most 50 per group. More is found only by typing. Nothing recent, nothing pinned.
- **MISSING** | HIGH | Effort: L, frontend only | NEW
- PostHog: `FS/lib/components/TaxonomicFilter/CategoryDropdown.tsx:55-90; recentTaxonomicFiltersLogic.ts:239; taxonomicFilterPinnedPropertiesLogic.ts:214`
- Ours: `W/components/property-filter/key-picker.tsx:38-141; W/components/property-filter/api.ts:51; W/components/series/api.ts:17`

### 21. No explanation of an event or property in the picker

- **In PostHog:** Hovering shows a card: description, tags, when last seen, raw name, examples, and links to view or edit it.
- **Here:** Name only.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `FS/lib/components/DefinitionPopover/DefinitionPopoverContents.tsx; FS/lib/components/TaxonomicFilter/InfiniteList.tsx`
- Ours: `W/components/series/event-picker.tsx:43-52; W/components/property-filter/key-picker.tsx:61-120`

### 22. Shortcuts for page addresses, screens and clicked texts

- **In PostHog:** In the event picker you choose an address, screen or clicked text and get a finished step such as "Pageview where URL = ...". In filters there are "Pageview URLs", "Screens" and "Email addresses" in the same way.
- **Here:** Pick $pageview, open its filter, pick $current_url, pick "is", type the address.
- **MISSING** | HIGH | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/insights/filters/ActionFilter/ActionFilterRow/ActionFilterRow.tsx:305-367; PA/editor/propertyTaxonomicGroupTypes.ts:29-36; PA/funnels/editor/FunnelsQuerySteps.tsx:65-71`
- Ours: `W/components/series/event-picker.tsx:50-57; W/components/property-filter/key-picker.tsx:67-120`

### 23. Properties are not limited to the chosen events

- **In PostHog:** The list knows which events are chosen and marks or leaves out properties never seen with them.
- **Here:** All properties of the project are offered, also those that this event never has.
- **MISSING** | MEDIUM | Effort: M, frontend only (server takes event_names) | NEW
- PostHog: `FS/scenes/insights/filters/ActionFilter/ActionFilterRow/ActionFilterRow.tsx:920; PA/editor/PropertyGroupFilters/PropertyGroupFilters.tsx:227`
- Ours: `W/components/property-filter/key-picker.tsx:52-54; W/components/property-filter/api.ts:51; crates/definitions/src/properties.rs:59`

### 24. Missing sources in insight filters

- **In PostHog:** Insights filter by session properties, feature flags of the event, clicked elements, event details (such as distinct id) and SQL.
- **Here:** Event, person, group and cohort. Session and flag exist in the component but insights do not ask for them. Stored filters of other kinds stay and count, but cannot be made.
- **MISSING** | HIGH | Effort: M, frontend only (session, SQL and element filters are read by the server) | NEW
- PostHog: `PA/editor/propertyTaxonomicGroupTypes.ts:20-38`
- Ours: `W/components/property-filter/index.tsx:41; W/components/property-filter/key-picker.tsx:67-120`

### 25. "Add series" opens a picker instead of adding a series

- **In PostHog:** "Add graph series" or "Add step" adds a finished row with the usual event at once; you then change the event.
- **Here:** The button opens the event picker, and the row appears once you have chosen. One click less for a chosen event, and no wrong series meanwhile.
- **BETTER HERE** | LOW | Effort: nothing to do | NEW
- PostHog: `FS/scenes/insights/filters/ActionFilter/entityFilterLogic.ts:500-502; seriesNode.ts:114`
- Ours: `W/components/series/series-editor.tsx:104-115`

### 26. Steps of a funnel cannot be dragged

- **In PostHog:** Drag a step to its new place.
- **Here:** "More" > Move up or Move down, one place at a time.
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/funnels/editor/FunnelsQuerySteps.tsx:57 (sortable)`
- Ours: `W/components/series/series-editor.tsx:230-236`

### 27. Order of trend series can be changed

- **In PostHog:** Series of a trend cannot be sorted (no "sortable" there).
- **Here:** Move up and Move down also for trends.
- **BETTER HERE** | LOW | Effort: nothing to do | NEW
- PostHog: `PA/editor/TrendsSeries.tsx; FS/scenes/insights/filters/ActionFilter/ActionFilter.tsx`
- Ours: `W/components/series/series-editor.tsx:101, 230-236`

### 28. Numbers of a session cannot be measured

- **In PostHog:** "Property value" also takes session properties: average session duration is two clicks.
- **Here:** Only event and person properties. The way around is an SQL expression.
- **MISSING** | MEDIUM | Effort: S, frontend only (the server reads session_properties) | NEW
- PostHog: `FS/scenes/insights/filters/ActionFilter/ActionFilterRow/ActionFilterRow.tsx:782-790`
- Ours: `W/components/series/series-editor.tsx:379-399`

### 29. Making an action out of a filtered event

- **In PostHog:** A banner under an event with filters offers "Save as action", and combined events can be split again.
- **Here:** Not offered; you build the action on its own page.
- **MISSING** | LOW | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/insights/filters/ActionFilter/ActionFilterRow/ActionFilterRow.tsx:949; ActionFilterGroup.tsx:118`
- Ours: `W/components/series/series-editor.tsx:216-250`

### 30. Test users switch: remembered and explained

- **In PostHog:** Turning it on or off is taken for the next insights of this visit. A gear leads to its settings; without rules it is locked and says why.
- **Here:** Each new insight starts with the usual of the project. No link to the rules, and the switch can be on without any rule existing.
- **DIFFERENT FLOW** | MEDIUM | Effort: S, frontend only | KNOWN (memory), NEW (gear and lock)
- PostHog: `PA/editor/filters/InsightTestAccountFilter.tsx:23-29; FS/scenes/insights/filters/TestAccountFilter/TestAccountFilter.tsx:20-60`
- Ours: `W/features/insights/editor.tsx:73-77; docs/differences.md:98`

### 31. Filters look and behave as chips

- **In PostHog:** A finished filter is a chip in one line; click it to change, x to remove. A new one opens the picker, then the value.
- **Here:** Each filter stays an open row with three fields and takes much height in the narrow panel.
- **DIFFERENT FLOW** | LOW | Effort: M, frontend only | NEW
- PostHog: `FS/lib/components/PropertyFilters/components/PropertyFilterButton.tsx`
- Ours: `W/components/property-filter/index.tsx:55-80`

### 32. Values list cannot be refreshed

- **In PostHog:** The list of values has "Refresh values".
- **Here:** No such button; you can type any value.
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/lib/components/PropertyFilters/components/PropertyValue.tsx:485-495`
- Ours: `W/components/property-filter/value-editor.tsx (ManyValues)`


## D. Breakdown, formulas, comparison, dates

### 33. Breakdown by session property, SQL, element or flag

- **In PostHog:** All are in the picker. "Session duration" and an SQL expression are the usual ones.
- **Here:** Event, person, group and cohort. Stored ones are kept but cannot be made.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/editor/filters/BreakdownFilter/TaxonomicBreakdownPopover.tsx:100-115`
- Ours: `W/components/series/breakdown-picker.tsx:27, 47, 69`

### 34. Settings of a breakdown

- **In PostHog:** Click the breakdown: bins for numbers, "Normalize paths", "Path cleaning", and one switch to hide "Other".
- **Here:** Only the limit. The server knows bins, normalising and hiding "Other", and copied insights keep them, but there is no control.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/editor/filters/BreakdownFilter/BreakdownTagMenu.tsx:39-165; GlobalBreakdownOptionsMenu.tsx:55-61`
- Ours: `W/components/series/breakdown-picker.tsx:136-165; crates/query/src/insights/breakdown.rs`

### 35. "More values" under the chart

- **In PostHog:** If a breakdown has more values than shown, a line below the chart says so with a button "Set to 50".
- **Here:** You raise the limit in the panel yourself.
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/trends/Trends.tsx:177-205`
- Ours: `W/components/series/breakdown-picker.tsx:150-163`

### 36. Interval does not follow the dates

- **In PostHog:** Changing the dates changes the interval: 24 hours by hour, 7 days by day, a year by month. Once you choose one yourself it is pinned, and can be unpinned.
- **Here:** The interval stays. "Last 24 hours" by day gives one or two points, a year by day gives 365, until you change it by hand.
- **DIFFERENT DEFAULT** | HIGH | Effort: S, frontend only | NEW
- PostHog: `FS/scenes/insights/insightVizDataLogic.ts:3190-3260; FS/lib/components/IntervalFilter/IntervalFilter.tsx:43-69; FS/lib/utils/dateFilters.ts:15-119`
- Ours: `W/features/insights/editor.tsx:382-394`

### 37. Date with a time, and exact ranges

- **In PostHog:** The custom range has a two-month calendar with an optional time, and a switch "Exact time range" that stops rounding to whole days.
- **Here:** From and To are dates without a time. No exact switch. A stored exact range is kept.
- **MISSING** | MEDIUM | Effort: M, frontend only (server reads explicitDate) | NEW
- PostHog: `FS/lib/components/DateFilter/DateFilter.tsx:228-262, 437, 459-490`
- Ours: `W/components/date-range-picker.tsx:113-140; crates/query/src/insights/range.rs:37`

### 38. Leave out the running period

- **In PostHog:** In the date menu: exclude incomplete periods (and chosen days of the week), so the last point is not a false drop.
- **Here:** Neither can be set. Copied settings still count.
- **MISSING** | MEDIUM | Effort: S, frontend only (server reads both) | KNOWN (days of the week), NEW (incomplete periods)
- PostHog: `FS/lib/components/DateFilter/DateFilter.tsx:493-500; PA/editor/filters/InsightDateFilter.tsx`
- Ours: `W/components/date-range-picker.tsx:50-82; crates/query/src/insights/range.rs:38; docs/differences.md:96`

### 39. Date menu does not say which dates it means

- **In PostHog:** Hovering "Last 7 days" shows the real first and last date; the same for the comparison.
- **Here:** Only the name.
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/lib/components/DateFilter/DateFilter.tsx; FS/lib/components/CompareFilter/CompareFilter.tsx`
- Ours: `W/components/date-range-picker.tsx:50-72`

### 40. Comparison with a time of your choice

- **In PostHog:** "Compare to [N] [days/weeks/months] earlier" is typed freely.
- **Here:** Period before, 1 week, 1 month or 1 year earlier. Others are shown if stored.
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/lib/components/CompareFilter/CompareFilter.tsx:147-161`
- Ours: `W/features/insights/editor.tsx:359-379`

### 41. Formulas

- **In PostHog:** "Formula mode" is a switch. A formula counts when you leave the field; letters are made capitals and wrong signs are dropped.
- **Here:** "Add formula" adds a row at once, calculated while you type; letters must be written as shown.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/editor/TrendsSeries.tsx:71-92; PA/trends/filters/TrendsFormula.tsx`
- Ours: `W/features/insights/editor.tsx:96-132`

### 42. Smoothing by the hour and minute

- **In PostHog:** 24-hour average for hours, 5-minute average for minutes.
- **Here:** Only for days (7 and 28).
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/lib/components/SmoothingFilter/smoothings.ts`
- Ours: `W/features/insights/editor.tsx:144-148, 216`

### 43. Interval of weekly and monthly active users

- **In PostHog:** Impossible intervals are greyed out with the reason.
- **Here:** All can be chosen.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/scenes/insights/insightVizDataLogic.ts:2576-2623`
- Ours: `W/features/insights/editor.tsx:386-394`


## E. Chart, table and looks

### 44. No table of results under the chart

- **In PostHog:** Under each trend, funnel and other chart a table lists every series: all dates, total/average/median (your choice is saved), share of the total, change to the period before; sortable, with pinned columns.
- **Here:** No such table on the page. A "Table" button replaces the chart by plain rows, and only shared pages have a table below.
- **MISSING** | HIGH | Effort: L, frontend only | NEW
- PostHog: `FS/queries/nodes/InsightViz/InsightVizDisplay.tsx:508-576; PA/shared/InsightsTable/`
- Ours: `W/charts/ui/Frame.tsx:35-57; W/features/insights/insight-result.tsx:94, 161`

### 45. Choosing which series are drawn

- **In PostHog:** Tick boxes in that table (one, or all). The choice is saved with the insight.
- **Here:** Click a name in the legend: only until you leave. To keep it, use the eye in "Look", which has the first 25 results. No "all or none".
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/shared/InsightsTable/; insightVizDataLogic toggleResultHidden; PA/trends/shared/useInsightsLegendConfig.tsx:20-46`
- Ours: `W/charts/ui/Legend.tsx:35-37; W/features/insights/result-looks.tsx:27, 76-79`

### 46. Funnel steps table

- **In PostHog:** Under a funnel: per step and breakdown value the people, conversion, drop-off, average and median time; click any number for its people, and tick values to compare.
- **Here:** The drawing, tooltips and a "Table" that replaces it, without clicks for people.
- **MISSING** | MEDIUM | Effort: L, frontend only | NEW
- PostHog: `PA/funnels/FunnelStepsTable/FunnelStepsTable.tsx:146-338, 189, 219`
- Ours: `W/features/insights/insight-result.tsx:252-330; W/charts/ui/DataTable.tsx`

### 47. Looks are in the left panel

- **In PostHog:** "Options (n)" beside the chart select holds every look; the left side has only the question itself, in parts that fold and show a summary. The width can be dragged and is remembered.
- **Here:** Looks are a long part at the end of the left panel, partly behind "More looks". Parts do not fold, and the panel is 22rem wide.
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/editor/InsightDisplayConfig.tsx:133-177; PA/editor/EditorFilters.tsx:163; PA/editor/EditorFiltersShell.tsx:114-123`
- Ours: `W/features/insights/editor.tsx:185-303; W/features/insights/insight-page.tsx:289`

### 48. Lines are straight and the legend is always there

- **In PostHog:** New charts have smooth lines and a legend only if you turn it on.
- **Here:** Straight lines; a legend as soon as there are two results, and it cannot be turned off, only moved.
- **DIFFERENT DEFAULT** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/editor/insightDisplayOptions.tsx:418-437, 586`
- Ours: `W/features/insights/query.ts:47-50; W/features/insights/parts.tsx:107-120`

### 49. Fewer looks for Lifecycle, Stickiness and Pie

- **In PostHog:** Lifecycle: stacked or not, percent, values. Stickiness: area, table, values, several axes. Pie: names of parts and the total.
- **Here:** Lifecycle: which states. Stickiness: a switch for bars. Pie: nothing of this. Copied settings are partly drawn.
- **MISSING** | LOW | Effort: M, frontend only | KNOWN in part
- PostHog: `PA/editor/insightDisplayOptions.tsx:353-405`
- Ours: `W/features/insights/editor.tsx:312-349; docs/differences.md:101`

### 50. Annotation from the chart

- **In PostHog:** Click the mark under a day: read its annotations, and "Add annotation" with date and insight already filled in; edit there too.
- **Here:** Marks are shown only. To add one you go to the page Annotations and enter the date.
- **MISSING** | HIGH | Effort: M, frontend only | NEW
- PostHog: `FS/lib/components/AnnotationsOverlay/AnnotationsOverlay.tsx:85-102; AnnotationsPopover.tsx:125`
- Ours: `W/features/annotations/on-charts.ts:33-57; W/charts/series/SeriesChart.tsx:182-194`

### 51. Show only one series with Shift

- **In PostHog:** A click on a legend name shows or hides it. No "only this" was found in the code we read.
- **Here:** Shift and click shows only this one.
- **BETTER HERE** | LOW | Effort: nothing to do | NEW
- PostHog: `PA/trends/shared/useInsightsLegendConfig.tsx`
- Ours: `W/charts/ui/Legend.tsx:37`


## F. Clicking a number: the people behind it

### 52. People list: search and switches

- **In PostHog:** A window with a search field and selects for series, day, breakdown value and step or status: you move to another day without closing it.
- **Here:** A panel for exactly the point you clicked. For the next day you close it and click again. No search.
- **MISSING** | HIGH | Effort: M, frontend only (server searches already) | NEW
- PostHog: `FS/scenes/trends/persons-modal/PersonsModal.tsx:159, 185-196`
- Ours: `W/features/insights/persons-panel.tsx:64-160; crates/query/src/insights/actors.rs:61, 478`

### 53. People list: recordings of this very moment

- **In PostHog:** Each person shows the recordings with the event, and one opens in a window at the right second. "View recordings" plays those of all people.
- **Here:** "Recordings" goes to the page of the person, to all their recordings, and leaves the insight.
- **MISSING** | HIGH | Effort: M, frontend only (server can answer matched_recordings) | NEW
- PostHog: `FS/scenes/trends/persons-modal/PersonsModal.tsx:215, 434-451, 456-535`
- Ours: `W/features/insights/persons-panel.tsx:128-140; crates/query/src/insights/actors.rs:172`

### 54. People list: more about each person

- **In PostHog:** A row unfolds to all properties; it says how many events the person has, sorted by that; the id is copied with a click.
- **Here:** Name (or mail) and id. Everything else is on the page of the person.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/trends/persons-modal/PersonsModal.tsx:397, 456-535, 537`
- Ours: `W/features/insights/persons-panel.tsx:112-142`

### 55. People list: go on from there

- **In PostHog:** "View events" opens the events of this point, "Open as new insight" opens the list as an insight.
- **Here:** Export CSV and Save as cohort only.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/trends/persons-modal/PersonsModal.tsx:310, 324`
- Ours: `W/features/insights/persons-panel.tsx:88-100`

### 56. Values of a formula cannot be clicked

- **In PostHog:** With one series in the formula you still see the people.
- **Here:** Never with a formula.
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/trends/TrendsLineChart/TrendsLineChart.tsx:193-196`
- Ours: `W/features/insights/actors.ts:45-47`

### 57. Export and cohort for groups

- **In PostHog:** CSV also for groups.
- **Here:** Neither button for groups.
- **MISSING** | LOW | Effort: S, frontend, perhaps backend | NEW
- PostHog: `FS/scenes/trends/persons-modal/PersonsModal.tsx:283`
- Ours: `W/features/insights/persons-panel.tsx:90-100`

### 58. Paths: menu on each step

- **In PostHog:** Each step has a menu: set as start, set as end, exclude, view funnel to here, copy the name.
- **Here:** A click shows the people. To start at a step or leave one out you copy its name into the panel at the left by hand.
- **MISSING** | HIGH | Effort: M, frontend only | NEW
- PostHog: `PA/paths/PathNodeCardButton.tsx:47-99`
- Ours: `W/charts/PathsChart.tsx:153-172; W/features/insights/actors.ts:87-103; path-settings.tsx:48-60`

### 59. Paths: who went on and who stopped

- **In PostHog:** A click on a step shows "Continuing" and "Dropping off", each with a number that opens its people.
- **Here:** The tooltip says how many "went no further", but these people cannot be opened. People of a connection can be.
- **MISSING** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `PA/paths/PathNodeCardMenu.tsx:36-72`
- Ours: `W/features/insights/actors.ts:87-103; W/charts/PathsChart.tsx:160-170`

### 60. Paths: start and end are typed

- **In PostHog:** Start and end are chosen from the real addresses, events and screens, also your wildcards.
- **Here:** Two plain text fields. A small mistake gives an empty chart. "Leave out" does offer events, but no addresses.
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `PA/paths/editor/PathsTarget.tsx:30-140`
- Ours: `W/features/insights/path-settings.tsx:48-61`

### 61. Paths: number of people on a way

- **In PostHog:** "Between [min] and [max] persons" hides rare or common ways.
- **Here:** Only the most ways shown.
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/paths/editor/PathsAdvanced.tsx:110-138`
- Ours: `W/features/insights/path-settings.tsx:93-95`

### 62. Funnel: paths before and after a step

- **In PostHog:** The "..." on each step has all five path links; they open in a new browser tab.
- **Here:** Click a step first, then the links are above its people. They replace the page.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/funnels/shared/FunnelStepPathLinks.tsx:49-69`
- Ours: `W/features/insights/persons-panel.tsx:103-113`

### 63. Funnel: what goes with success

- **In PostHog:** Not in PostHog any more (it gives SQL for it).
- **Here:** Under each funnel: events and properties that go with success or failure.
- **BETTER HERE** | MEDIUM | Effort: nothing to do | KNOWN
- PostHog: `docs/differences.md:102`
- Ours: `W/features/insights/correlation.tsx; insight-page.tsx:335`

### 64. Retention: grid of people

- **In PostHog:** A click on a row opens a grid: each person, with a mark for every period they came back.
- **Here:** A list of the people of the group. You do not see who came back when.
- **MISSING** | MEDIUM | Effort: M, frontend only (server gives the appearances) | NEW
- PostHog: `PA/retention/RetentionModal.tsx:176-262`
- Ours: `W/features/insights/actors.ts:76-85; W/charts/RetentionTable.tsx:123; crates/query/src/insights/retention.rs:914-977`


## G. Export, refresh and other actions

### 65. Excel files

- **In PostHog:** Insights, people and SQL results export as CSV and XLSX.
- **Here:** CSV (SQL also JSON). No XLSX.
- **MISSING** | MEDIUM | Effort: M, frontend and backend (or built in the browser) | NEW
- PostHog: `PA/insightScene/sidePanel/InsightPanelActions.tsx:158-181; FS/scenes/data-warehouse/editor/OutputPane.tsx:515-524`
- Ours: `W/charts/ui/Frame.tsx:57-69; W/features/sql/results.tsx:76-81`

### 66. Copy the chart as a picture

- **In PostHog:** "Copy image" puts it on the clipboard.
- **Here:** PNG is a download only.
- **MISSING** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/insightScene/sidePanel/InsightPanelActions.tsx:107`
- Ours: `W/charts/ui/Frame.tsx:69`

### 67. Exports are at hand and instant

- **In PostHog:** PNG and CSV are made on the server: you wait for a message and find them again under Exports.
- **Here:** A button on the chart, and the file is there at once.
- **BETTER HERE** | LOW | Effort: nothing to do | NEW
- PostHog: `FS/lib/components/ExportButton/exportsLogic.ts`
- Ours: `W/charts/ui/Frame.tsx:57-69`

### 68. Refresh at any time, and Stop

- **In PostHog:** "Refresh" is locked for some minutes after a calculation.
- **Here:** Refresh always works; while it calculates there is "Stop" with the seconds.
- **BETTER HERE** | MEDIUM | Effort: nothing to do | NEW
- PostHog: `FS/queries/nodes/InsightViz/ComputationTimeWithRefresh.tsx:31, 108; FS/scenes/insights/insightLogic.tsx:115`
- Ours: `W/components/query-view.tsx:71-83, 109`

### 69. An insight as SQL

- **In PostHog:** "Edit in SQL editor" opens any trend or funnel as its SQL.
- **Here:** Not offered.
- **MISSING** | MEDIUM | Effort: L, frontend and backend (the server must give the SQL as HogQL) | NEW
- PostHog: `PA/insightScene/sidePanel/InsightPanelActions.tsx:205-215`
- Ours: `W/features/insights/insight-page.tsx:233-253`

### 70. View and edit the source

- **In PostHog:** "View source" shows the JSON of the query and lets you change anything.
- **Here:** Not in the app (the address holds it).
- **MISSING** | LOW | Effort: M, frontend only | NEW
- PostHog: `PA/insightScene/sidePanel/InsightPanelToggles.tsx:46`
- Ours: `W/features/insights/insight-page.tsx:233-253, 297-300`

### 71. Copy to another project

- **In PostHog:** In the actions of an insight.
- **Here:** Not offered.
- **MISSING** | LOW | Effort: M, frontend and backend | NEW
- PostHog: `PA/insightScene/sidePanel/InsightPanelActions.tsx:96`
- Ours: `W/features/insights/insight-page.tsx:233-253`

### 72. Save the people of an insight as a cohort from its menu

- **In PostHog:** An action of an SQL insight with persons.
- **Here:** Under the results in the SQL editor and in the people panel; not in the menu of the insight.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `PA/insightScene/sidePanel/InsightPanelActions.tsx:218`
- Ours: `W/features/sql/results.tsx:17`


## H. List of insights

### 73. No menu on a row

- **In PostHog:** "..." on each row: view, edit, rename, duplicate, delete.
- **Here:** Only the star. To rename, copy or delete you open each insight.
- **MISSING** | HIGH | Effort: M, frontend only | NEW
- PostHog: `PA/savedInsights/SavedInsights.tsx:234-309`
- Ours: `W/features/insights/insights-page.tsx:56-110`

### 74. Nothing for several insights at once

- **In PostHog:** Tick rows, then add or remove tags or delete them all, with undo.
- **Here:** One at a time.
- **MISSING** | MEDIUM | Effort: M, frontend and backend (or many single requests) | NEW
- PostHog: `PA/savedInsights/SavedInsights.tsx:502-553; FS/scenes/saved-insights/savedInsightsLogic.ts:707-722`
- Ours: `W/features/insights/insights-page.tsx:143-160`

### 75. Filters of the list

- **In PostHog:** Type, several tags and several creators, chosen from menus; favourites.
- **Here:** Kind, favourites, "Mine", and one tag by clicking it in a row. No other person, no list of tags.
- **MISSING** | MEDIUM | Effort: S, frontend only (server reads created_by and tags) | NEW
- PostHog: `FS/scenes/saved-insights/SavedInsightsQuickFilters.tsx:29-59`
- Ours: `W/features/insights/insights-page.tsx:120-140; crates/product/src/insights.rs:185-189`

### 76. Created and last viewed

- **In PostHog:** Columns "Created" and "Last viewed", both sortable.
- **Here:** "Changed" only.
- **MISSING** | LOW | Effort: S, frontend only (server has last_viewed_at) | NEW
- PostHog: `PA/savedInsights/SavedInsights.tsx:187, 214`
- Ours: `W/features/insights/insights-page.tsx:91-98; crates/product/src/insights.rs:60`

### 77. Tabs beside the list

- **In PostHog:** "My insights", "Alerts", "Notifications" (subscriptions) and "History" (who changed which insight) are tabs of the same page.
- **Here:** "Mine" is a button, alerts and subscriptions are a page of their own, and the history of all insights is in the activity in Settings.
- **DIFFERENT FLOW** | LOW | Effort: M, frontend only | NEW
- PostHog: `PA/savedInsights/SavedInsights.tsx:405-423`
- Ours: `W/features/insights/insights-page.tsx:120-140; W/features/alerts/nav.ts:9`

### 78. Pages or "Load more"

- **In PostHog:** 30 per page with page numbers; the page is in the address.
- **Here:** "Load more" at the end; after going back you start with the first ones.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/scenes/saved-insights/savedInsightsLogic.ts:44, 582`
- Ours: `W/features/insights/insights-page.tsx:150-156`


## I. Keyboard

### 79. Shortcuts

- **In PostHog:** New insight (Ctrl+Alt+N), kinds (Ctrl+Alt+1 to 7), S-Q-L for the SQL editor, "?" for help, left navigation (Ctrl+B), and Ctrl+K.
- **Here:** Ctrl+K only, plus Ctrl+Enter in SQL. "New insight" is a command in Ctrl+K.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `FS/lib/components/Shortcuts (keyBinds); PA/newInsightMenu/newInsightsMenu.tsx:42-49; NewInsightMenu.tsx:384`
- Ours: `W/app/shell.tsx:38-42; W/components/code-editor-impl.tsx:161`


## J. SQL editor

### 80. Tabs inside the page

- **In PostHog:** One query per browser tab; "+" opens a new browser tab. The text of the last visit is brought back.
- **Here:** Tabs in the page, kept in the browser with their text, chart and changes; a closed one is still in the history.
- **BETTER HERE** | MEDIUM | Effort: nothing to do | NEW
- PostHog: `FS/scenes/data-warehouse/editor/QueryWindow.tsx:310-323; sqlEditorLogic.tsx:4303-4330`
- Ours: `W/features/sql/tab-bar.tsx:35-52; W/features/sql/store.ts:32-42`

### 81. History of what you ran

- **In PostHog:** History shows the saved versions of an insight, with the difference and "Restore". Queries that were never saved are not in it.
- **Here:** The last 100 runs with time, rows and failures, in this browser. No versions of a saved SQL insight, and no restore.
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only (versions need the backend) | NEW
- PostHog: `FS/scenes/data-warehouse/editor/QueryHistoryModal.tsx (Restore); InsightHistory.tsx`
- Ours: `W/features/sql/history.tsx:17-50; W/features/sql/store.ts:26`

### 82. Run only a part

- **In PostHog:** Several queries with ";" are allowed: Ctrl+Enter runs the one at the cursor, a marked text runs alone, Ctrl+Shift+Enter runs the inner SELECT at the cursor.
- **Here:** The whole text is one query. To try a part you copy it into another tab.
- **MISSING** | HIGH | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/data-warehouse/editor/RunButton.tsx:60-85; multiQueryUtils.ts; FS/lib/monaco/CodeEditorImpl.tsx:579-610`
- Ours: `W/features/sql/sql-page.tsx:68-74; W/components/code-editor-impl.tsx:159-163`

### 83. Tidy up the SQL

- **In PostHog:** "Format document" by key (Shift+Alt+F) or right click.
- **Here:** None.
- **MISSING** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `FS/lib/monaco/hogQLFormattingProvider.ts:69-74; QueryWindow.tsx:437`
- Ours: `W/components/code-editor-impl.tsx (no formatter)`

### 84. Find and replace, and the Tab key

- **In PostHog:** Editor of VS Code: Ctrl+F and Ctrl+H, Tab indents, many cursors, F1 for all commands.
- **Here:** Tab leaves the editor on purpose, and there is no search in it, so Ctrl+F searches the page.
- **MISSING** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `FS/lib/monaco/CodeEditorImpl.tsx (Monaco)`
- Ours: `W/components/code-editor-impl.tsx:159-170`

### 85. Right click on a table

- **In PostHog:** Menu of a table: "Query" (SELECT of its columns), copy its name, add a join or a computed column. Hovering a table name in the text shows its columns.
- **Here:** A click inserts the name. No ready query, no menu, no hover help.
- **MISSING** | MEDIUM | Effort: M, frontend only for Query and Copy | NEW
- PostHog: `FS/scenes/data-warehouse/editor/sidebar/QueryDatabase.tsx:585-665; QueryWindow.tsx:438-444`
- Ours: `W/features/sql/schema-browser.tsx:34-35, 115, 146`

### 86. Results and chart beside each other

- **In PostHog:** Tabs "Results" and "Visualization", or both side by side. You see the rows while you make the chart.
- **Here:** "Show as" shows one or the other, so you switch back and forth.
- **DIFFERENT FLOW** | MEDIUM | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/data-warehouse/editor/outputPaneLogic.ts:3-7; OutputPane.tsx:382-400, 896-935`
- Ours: `W/features/sql/results.tsx:67`

### 87. Copy results

- **In PostHog:** Copy all as CSV, JSON, Excel or Markdown; right click copies a cell.
- **Here:** Export makes files only; a cell is marked and copied by hand.
- **MISSING** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `FS/scenes/data-warehouse/editor/OutputPane.tsx:478-504, 606, 1252`
- Ours: `W/features/sql/results.tsx:76-81`

### 88. Changing and deleting variables

- **In PostHog:** The Variables menu lists all with a search; insert, set a value, change, delete, and a page to manage them.
- **Here:** "New variable" only. Used ones get a field below the text. A wrong default can be mended only through the API.
- **MISSING** | MEDIUM | Effort: S, frontend only (server has PATCH and DELETE) | NEW
- PostHog: `FS/scenes/data-warehouse/editor/QueryVariablesMenu.tsx:95-146, 253-271`
- Ours: `W/features/sql/variables.tsx; W/features/sql/api.ts:157-167; W/api/schema.d.ts:3054-3066`

### 89. Filters block

- **In PostHog:** A button "Filters" is always there, warns if the text has no {filters}, and a change runs the query again.
- **Here:** The block appears once {filters} is in the text (More > Insert filters); a change waits for Run.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/scenes/data-warehouse/editor/QueryFiltersMenu.tsx:30-200`
- Ours: `W/features/sql/sql-page.tsx:129-131, 190-192`

### 90. Saving an SQL insight

- **In PostHog:** Asks for a name and shows the result in the dialog, then opens the insight; from a dashboard it goes back there.
- **Here:** Asks for name and description and stays in the editor.
- **DIFFERENT FLOW** | LOW | Effort: S, frontend only | NEW
- PostHog: `FS/scenes/data-warehouse/editor/sqlEditorLogic.tsx:3084-3200`
- Ours: `W/features/sql/sql-page.tsx:404-430`

### 91. Editing a saved SQL insight

- **In PostHog:** "Edit" leads to the full editor.
- **Here:** The insight page has a small editor (no tables, no history, no chart settings); "Open in the SQL editor" is a link beside it.
- **DIFFERENT FLOW** | MEDIUM | Effort: S, frontend only | NEW
- PostHog: `PA/insightScene/openInsightEditor.ts`
- Ours: `W/features/insights/insight-page.tsx:295-296`

### 92. Address of a query

- **In PostHog:** The text is always in the address, so you can copy it or go back in the browser.
- **Here:** The address stays empty; "Copy link to this text" is in More.
- **DIFFERENT FLOW** | LOW | Effort: M, frontend only | NEW
- PostHog: `FS/scenes/data-warehouse/editor/sqlEditorLogic.tsx:4236 (syncUrlWithQuery)`
- Ours: `W/features/sql/sql-page.tsx:125-127, 258-285`

### 93. A link never runs by itself, and mistakes are clickable

- **In PostHog:** Errors are marked in the text and listed.
- **Here:** A link from somebody fills a tab and waits. Below the text: "Line 3, column 5", which jumps there, or "No mistakes found".
- **BETTER HERE** | LOW | Effort: nothing to do | NEW
- PostHog: `FS/scenes/data-warehouse/editor/QueryWindow.tsx:475-484`
- Ours: `W/features/sql/sql-page.tsx:258-285, 339-370`

### 94. Saved views, materialised views, sources, metrics, endpoints

- **In PostHog:** "Save as view" and the rest of the data warehouse are part of the editor and its tree.
- **Here:** SQL insights only.
- **MISSING** | LOW | Effort: L, frontend and backend | KNOWN
- PostHog: `FS/scenes/data-warehouse/editor/sqlEditorLogic.tsx:2703-2751`
- Ours: `docs/differences.md:95, 194`

### 95. Forms and looks of SQL results

- **In PostHog:** 2D heat map, scatter, box plot, proportion bar, metric; switch rows and columns, pin columns.
- **Here:** Table, lines, areas, bars, pie, ring, number. Copied others show a table with a note.
- **MISSING** | LOW | Effort: L, frontend only | KNOWN
- PostHog: `FS/queries/nodes/DataVisualization/Components/TableDisplay.tsx:73-176; SeriesTab.tsx:95; Table.tsx:404`
- Ours: `W/features/sql/results.tsx:67; docs/differences.md:99-100`


## Flows that are the same

- The six kinds of insight, and a switch between them above the chart.
- Presets of the date picker, and "last N hours/days/weeks/months".
- Several series, rename, combine, duplicate and remove; a filter per series; counting by total, persons, sessions, groups, weekly and monthly active, first time, per person and by a number, median, percentiles and SQL.
- Filter groups with "all" or "any", duplicated and removed; the operators, relative dates and values from real data.
- Up to three breakdowns for trends, one for funnels and retention, with a limit of your choice. A world map breaks down by country by itself.
- Funnels: view, order, time to finish, percentages, direction, exclusions, optional steps, which step decides the breakdown, bins, people of converted and lost.
- Retention: first and returning event, period, own lengths, mean, share, minimum number of events, cumulative, 24-hour windows, value of a property.
- Goal lines, trend lines, moving average, confidence bands, logarithmic scale, percent stack, format of numbers, colours and names of results.
- Click on a point, bar, country or cell shows the people; CSV of all of them; save them as a cohort.
- Favourites, tags, share link, alerts and subscriptions from the insight; delete with a question and undo.
- Draft of a query in the address of an insight, so that a changed insight can be sent as a link.
- SQL: Ctrl/Cmd+Enter, completion for tables, columns and variables, checks while you type, a row in full, sorting in the table, variables with fields, `{filters}`, colours by rules, saving persons as a cohort, a hint when a LIMIT cut the result.

## Seen in PostHog but left out

Only behind flags in the code read: drag on a chart to zoom, quarter and year as interval, chart gallery, data checks, "Explain chart", anomalies tab, home tab, journeys (paths version 2), metrics insight, vim mode, drafts of views, menu bar File/Edit, "leave out what follows ?" in paths (ours has it without a flag). Parts for its AI, notebooks, Terraform, endpoints and data sources are "Not built" in `docs/differences.md`.

## Not settled

- Whether PostHog really asks nothing when you leave a changed insight (7): no such guard was found in the insight code, but a general one outside it was not searched for everywhere.
- How PostHog's legend reacts to Shift or double click (51): that is in its chart library, which was not read.
- What the row "Table" of a chart offers on phones, and how both behave with slow answers: needs a browser.
- Read only in part: PostHog's `queryDatabaseLogic`, `sqlEditorLogic` and the tabs for looks of SQL charts, tooltips of its charts, the alert and subscription dialogs, and the pages of dashboards (other areas). The new look behind `TODAY_RAIL_NAV` was not compared separately.
- Impact is a judgement from reading, not from watching somebody work.
