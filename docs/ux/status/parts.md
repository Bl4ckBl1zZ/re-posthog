# Lane `parts`: shared parts, pickers and filters

The lane is merged, and v0.2.0 was compiled and tested as a whole. What each run showed is in the report of the round; what is not fully done stands in [LEFT.md](../LEFT.md), and differences that stay in [differences.md](../../differences.md).

## Entries

| Entry | State | What |
|---|---|---|
| 1-shell 41, tags with suggestions | done | `TagEditor`: click, type, choose from the tags of the project, saved at once, `growth` becomes `Growth` if that exists. On all pages that have tags |
| 1-shell 42, many rows at once | done | `selection` of `DataTable` (box in the header, Shift for a range) and `BulkBar`, on the lists |
| 2-insights 19, readable names | done | `lib/labels.ts`: pickers, series, filters, breakdowns, legends and tables |
| 2-insights 20, categories, recent, pinned | done | All, Recent, Pinned and each category; categories can be docked; more by scrolling, 50 at a time |
| 2-insights 21, explaining card | done | Description, examples of known properties, tags, type, first and last seen, raw name, pin, link to view or edit |
| 2-insights 22, addresses, screens, clicked texts | done | In the picker of events (series, steps), and as finished filters: page addresses, screens, email addresses. In a search over all groups they need 3 letters, as they read events |
| 2-insights 23, properties of the chosen events | done | In filters, breakdowns and measures of a series. Others are left out until "Show also properties that were never seen with this event". Filters of the whole insight need `eventNames` from its lane |
| 2-insights 24, missing sources | done | Session, flags of the event, elements, event details, SQL. For filters of a series; those of the whole insight are up to the lane `insights` |
| 2-insights 32, "Refresh values" | done | A line above the list of values with the button, for all properties whose values the server lists |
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

## Added to the signatures

- `SceneHeader`: `suffix`, right behind the name. `startEditing` opens it with the name in its box, for a new thing. It counts once, when the
  head is first drawn, so draw the head only when it is known that the thing is new.
- `useShortcut` takes any number of keys in a row: `s then q then l`, each within 1.5 s of the one before. Keys that do something by themselves run
  at once, so while a page has a shortcut `s`, lines that begin with `s` do not work there.
- `TaxonomicGroup`: `email_addresses`, `flags`. `TaxonomicItem`: `propertyType`. `name` is the raw name; use `labels.ts` to show it. The value of a
  flag in an event is `$feature/<key>`.
- `TaxonomicPicker`: `teamId`, `defaultOpen`, `onOpenChange`, `align`, `accept`. `FilterBar`: `teamId`, `accept`. It only ever gives finished filters.
- `accept` is a function that gets the item, or a list of values that are fine. In `FilterBar` it also counts when a chip gets another property.
- `Dialog`: `size="xl"` (100rem) and `fillHeight`. `SidePanel`: `size="xl"`. `MultiCombobox`: `refresh`.
- `useListMemory` keeps the filters when a link outside of `<main>` opens the same page again. `reopen(path)` is for menus that go there by themselves.
  A link inside of the page to its bare address still clears. New: `useSearchText`.
- `filterOf(item)` and `itemOf(filter)` go from one to the other.
- `PropertyFilterEditor`: `eventNames`, and `INSIGHT_TYPES` for its `types`. `KeyPicker`: `eventNames`, `withShortcuts`.
- `DateRangePicker`: `withTime`, `withExact`, `size`. `DateRange`: `explicitDate`.
- `Button`, `IconButton`, `MenuItem`: `disabledReason`. `EmptyState`: `boxed`. `Popover`: `side`.
- `testing/render.tsx`: `renderInProject`, for a part that needs a project in its address. `testing/in-sight.ts`: `watchSight`, for lists that load by scrolling.

## Changes of the API

None.
