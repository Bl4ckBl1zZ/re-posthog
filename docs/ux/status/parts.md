# Lane `parts`: shared parts, pickers and filters

Branch `ux/parts`. **Nothing here was compiled, type-checked, linted or tested.** It was written and read only. The first run of the
compiler and of the tests is that of the round.

## Entries

| Entry | State | What |
|---|---|---|
| 1-shell 41, tags with suggestions | partly | `TagEditor` is done: click, type, choose from the tags of the project, saved at once, `growth` becomes `Growth` if that exists. Missing: the server has no list of all tags (see below), so until then it suggests only tags that the app has loaded. The pages have to use it, which is up to their lanes |
| 1-shell 42, many rows at once | partly | `selection` of `DataTable` (box in the header, Shift for a range) and `BulkBar` are done. The actions on each page are up to its lane |
| 2-insights 19, readable names | partly | `lib/labels.ts`, and all pickers, series, filters and breakdowns. Legends, tables and pages outside of `components/` are up to their lanes |
| 2-insights 20, categories, recent, pinned | done | All, Recent, Pinned and each category; categories can be docked; more by scrolling, 50 at a time |
| 2-insights 21, explaining card | done | Description, examples of known properties, tags, type, first and last seen, raw name, pin, link to view or edit |
| 2-insights 22, addresses, screens, clicked texts | done | In the picker of events (series, steps), and as finished filters: page addresses, screens, email addresses. In a search over all groups they need 3 letters, as they read events |
| 2-insights 23, properties of the chosen events | done | In filters, breakdowns and measures of a series. Others are left out until "Show also properties that were never seen with this event". Filters of the whole insight need `eventNames` from its lane |
| 2-insights 24, missing sources | done | Session, flags of the event, elements, event details, SQL. For filters of a series; those of the whole insight are up to the lane `insights` |
| 2-insights 25, 27 | - | "Better here", nothing to do |
| 2-insights 26, dragging steps | done | A handle at each row; "Move up" and "Move down" stay for the keyboard. Also for trends (27) |
| 2-insights 28, numbers of a session | done | "Property value" takes session properties |

All shared parts that `BUILD.md` gives to this lane exist with its signatures.

## Compared with PostHog's layout

| Part | Now the same | Still different |
|---|---|---|
| Date range | One list in PostHog's order, "In the last", from a date until now, fixed range with two months, time of day, exact range | Minutes and hours are typed, not picked in columns |
| Picker | Search on top, category at the right, card beside it, sizes | No "Suggested filters"; no groups of products that wait for the owner (data warehouse and so on) |
| Table | Capital headers, sizes, menu at the end, boxes, "Configure columns", third click takes the order away | Rows that open have no virtual scrolling. Our lists keep "Load more" below, also with `autoLoad` |
| Dialog | Near the top, line below the title and above the buttons | - |
| Menu, tabs, badge, empty state | Sizes and gaps | Our icons and no mascots, on purpose |
| Panel of a row | Its edge can be dragged, and it remembers the width | - |
| Head of a page | Name and text edited in place, stays in sight, button for the panel | - |
| Controls | - | 32 px high, PostHog has 33; text is 13 px, PostHog has 14. These tokens were kept, as every page depends on them |

An unknown `$foo_bar` is shown as "Foo bar"; PostHog shows it raw.

## Wanted from others

**Server**
- `GET /api/projects/:id/tags/`: all tags of the project as a list of texts. No lane had it at the last look. Until then the request
  answers 404 each time an editor is opened, and the app goes on with the tags it knows.
- `event_definitions/?search=`: find each word by itself, as `property_definitions/` does. "order placed" is found, "placed order" is not.

**shell**
- Mount `ShortcutHelp` (`components/shortcut-help.tsx`) once. It opens with `?`.
- Call `setProjectCalendar({ timeZone, weekStart })` of `lib/date-range.ts` when a project opens. Without it, calendars use the time
  zone of the browser and weeks from Sunday.
- `SceneHeader` has the button that opens the panel, so the frame needs none. `ScenePanel` uses your `useScenePanelHost`.

**insights**
- Pass `eventNames` to the filters of the whole insight, and `withExact` to its date picker. `email_addresses` can be added to `SOURCES`.
- The server names events raw in its results: use `eventLabel` in legends and tables.

**replay**
- `resolveDate` in `features/replay/filters.ts` reads a time without a zone as the time of the browser, not of the project.

**All lanes with a date picker**
- It offers the time of day now. A page whose server takes only days passes `withTime={false}`.

**All lanes**
- Use `TagEditor`, `selection` and `BulkBar` in your lists (41, 42).
- `DialogActions` has a line above it now. `features/experiments/new-page.tsx` uses it outside of a dialog, where the line shows too.

**web/README.md** (outside of this lane): the table of components misses `SceneHeader`, `ScenePanel`, `TaxonomicPicker`, `FilterBar`, `FilterChip`,
`BulkBar`, `TagEditor`, `BackLink`, `AppLink`, `ShortcutHelp`, `Calendar`, `AutoLoad`.

## Added to the signatures

- `SceneHeader`: `suffix`, right behind the name. `startEditing` opens it with the name in its box, for a new thing. It counts once, when the
  head is first drawn, so draw the head only when it is known that the thing is new.
- `useShortcut` takes any number of keys in a row: `s then q then l`, each within 1.5 s of the one before. Keys that do something by themselves run
  at once, so while a page has a shortcut `s`, lines that begin with `s` do not work there.
- `TaxonomicGroup`: `email_addresses`, `flags`. `TaxonomicItem`: `propertyType`. `name` is the raw name; use `labels.ts` to show it. The value of a
  flag in an event is `$feature/<key>`.
- `TaxonomicPicker`: `teamId`, `defaultOpen`, `onOpenChange`, `align`, `accept`. `FilterBar`: `teamId`. It only ever gives finished filters.
- `filterOf(item)` and `itemOf(filter)` go from one to the other.
- `PropertyFilterEditor`: `eventNames`, and `INSIGHT_TYPES` for its `types`. `KeyPicker`: `eventNames`, `withShortcuts`.
- `DateRangePicker`: `withTime`, `withExact`, `size`. `DateRange`: `explicitDate`.
- `Button`, `IconButton`, `MenuItem`: `disabledReason`. `EmptyState`: `boxed`. `Popover`: `side`.
- `testing/render.tsx`: `renderInProject`, for a part that needs a project in its address. `testing/in-sight.ts`: `watchSight`, for lists that load by scrolling.

## Changes of the API

None.

## `docs/differences.md`

No row goes or changes by this lane.

## Likely to break in the round

**Compiler**
- `@/app/scene-panel` comes with the lane `shell`. Without it nothing that uses `scene.tsx` compiles.
- `components/menu.tsx` has a function and an interface with the name `MenuItem`. Imports with `type` get the interface, as meant.
- `PropertyFilter`: `OtherFilter` is only `hogql` and `person_metadata` now. A `switch` over the types elsewhere may miss some.
- Optional props under `exactOptionalPropertyTypes`, and props of Base UI, which were only read.
- `renderInProject` builds a small router, whose types were not checked.

**Tests of others that look for raw names**
- `features/actions/actions.test.tsx:28`, `features/dashboards/dashboards.test.tsx:138`, `features/replay/replay.test.tsx:71`, `e2e/replay.spec.ts:13`,
  `e2e/sql.spec.ts:58`.
- Perhaps `definitions.test.tsx:25`, `e2e/explore.spec.ts`, `e2e/live.spec.ts:36`, `e2e/sql.spec.ts:38`.
- Tests that use the old buttons of the date range ("Use rolling range", "Use fixed dates").

**Pictures:** every one with a table, tab, menu, dialog or date range is different, and has to be taken anew.
