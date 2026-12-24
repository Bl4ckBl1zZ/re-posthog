# How the flows are brought to PostHog's

Order of the owner, 2026-12-24: close every entry of [the list](README.md), down to the small details, and give every page
the same layout as PostHog. Release: v0.2.0. The rules of `AGENTS.md` hold: write everything first, nothing is built or tested before the word "round".

## What "the same" means

- **Layout:** the same regions in the same places, with the same order, default sizes, collapsing, resizing, tabs, column order, button
  placement, menus (entries and their order), empty states and dialogs or drawers. Sizes and gaps as close as our tokens allow.
- **Flow:** the same number of steps, defaults, memory, keys, undo, autosave, and what the address holds.
- **Not the same, on purpose:** logo, name, mascot, illustrations and brand colours of PostHog. Use our tokens and `lucide-react`.
- Read PostHog for behaviour and write our own code. Nothing is copied line by line. Never open `ee/`.
- Reference: `C:\Users\user\rewrite\ref\posthog`, its classic shell. What is off behind a feature flag there is not a goal.
- **Better here** entries stay, if they do not stand in the way of the layout. Safety stays: no raw HTML of events, no pictures of
  other servers before a click, limits of memory, CSP, checks of rights on the server.
- Entries that are whole products (sign-in by SSO, transformations, sources, evaluations, playground, notebooks, heatmaps,
  toolbar, workflows, assistant, data warehouse) wait for the owner. Leave their places out, do not show dead buttons.

## Lanes

Each lane has a worktree of its own and the branch `ux/<lane>`. It owns the folders named here and edits nothing else. If it needs a change
elsewhere, it writes it into its status file under "Wanted from others".

| Lane | Entries | Owns in `web/src` | Migrations |
|---|---|---|---|
| `shell` | 1-shell: 1-22, 43, 46 | `app/` | 0053, 0054 |
| `parts` | shared parts below, 1-shell: 41, 42; 2-insights: 19-28 | `components/`, `lib/`, `styles.css`, `testing/` | - |
| `settings` | 1-shell: 23-40, 44, 45 | `features/settings`, `auth`, `instance`, `discussion` (new) | 0055, 0056 |
| `insights` | 2-insights: all of the editor, view, results, people list, charts and the list | `features/insights`, `charts/` | 0057 |
| `sql` | 2-insights: the SQL editor and variables | `features/sql` | 0058 |
| `dashboards` | 3-dashboards: dashboards, home, annotations | `features/dashboards`, `annotations` | 0059, 0060 |
| `web` | 3-dashboards: alerts, subscriptions, web analytics | `features/alerts`, `web-analytics` | 0061 |
| `replay` | 4-people-replay: replay | `features/replay` | 0062, 0063 |
| `people` | 4-people-replay: events, sessions, live, persons, groups | `features/events`, `persons` | 0064, 0065 |
| `data` | 4-people-replay: cohorts, actions, definitions | `features/cohorts`, `actions`, `definitions` | 0066 |
| `flags` | 5-flags-errors: flags, early access, experiments, entries for all lists | `features/flags`, `experiments` | 0067, 0068 |
| `errors` | 5-flags-errors: surveys, errors | `features/surveys`, `errors` | 0069, 0070 |
| `logs` | 6-logs-ai-rest: logs, traces | `features/logs` | 0071 |
| `ai` | 6-logs-ai-rest: AI, destinations, exports, old addresses, missing products | `features/ai`, `destinations` | 0072 |
| `mcp` | our own `/mcp` on MCP 2026-07-28, stateless, with PostHog's tool names and sign-in by OAuth; older clients and PostHog's own MCP server work too | `features/oauth` (new) | 0073, 0074 |

Every lane also changes the server crates that belong to its product, with tests. A migration only adds, works while the old version still runs,
and is quick on a table with 13 million events. Unused numbers stay free. After a change of the API: write the entry in `web/openapi.json` and `schema.d.ts` **not** by
hand; use `request()` in `api.ts` and note it, both files are generated in the round.

## Shared parts

These names and signatures are fixed. The lane in brackets writes them; all others import them at once, although they do not exist in their worktree yet.
Something may be added to a signature, nothing changed. Existing props of existing parts stay valid.

```ts
// components/scene.tsx (parts): the head of a page. Click on name or text edits it in place, Enter or leaving saves, Escape gives up.
SceneHeader(props: { name: string; onRename?: (name: string) => Promise<unknown>; description?: string | null
  onDescribe?: (text: string) => Promise<unknown>; canEdit?: boolean; icon?: ReactNode; back?: ReactNode; actions?: ReactNode; children?: ReactNode })
// The panel at the right with actions, tags and facts. The shell gives it its place and remembers if it is open.
ScenePanel(props: { children: ReactNode })
ScenePanelSection(props: { title?: string; children: ReactNode })
ScenePanelAction(props: { icon: ReactNode; label: string; onClick?: () => void; href?: string; danger?: boolean; disabledReason?: string; shortcut?: string })

// app/scene-panel.tsx (shell)
ScenePanelSlot(), useScenePanel(): { open: boolean; toggle(): void }

// lib/list-memory.ts (parts): keeps the search of a list for each project and browser.
useListMemory<S extends object>(options: { key: string; search: S; navigate: (search: S) => void; keep: (keyof S)[] }): void
rememberedSearch<S>(teamId: number, key: string): S | undefined
// components/back-link.tsx (parts): leads to the list with the search it had.
BackLink(props: { to: string; memoryKey: string; children: ReactNode })

// lib/shortcuts.ts (parts): 'mod+n', 'g then d', 'shift+r'. Off while typing or while a dialog is open. All are listed at "?".
useShortcut(keys: string, label: string, run: () => void, options?: { enabled?: boolean; group?: string }): void

// lib/labels.ts (parts)
eventLabel(name: string): string; propertyLabel(name: string, kind?: string): string; describeEvent(name: string): string | undefined

// components/taxonomic-picker.tsx (parts): categories, search over all, recent and pinned, card that explains, pages by scrolling.
type TaxonomicGroup = 'events' | 'actions' | 'event_properties' | 'person_properties' | 'group_properties' | 'session_properties'
  | 'cohorts' | 'elements' | 'feature_flags' | 'event_metadata' | 'page_urls' | 'screens' | 'autocapture_texts' | 'recordings' | 'logs' | 'sql'
interface TaxonomicItem { group: TaxonomicGroup; name: string; value: string | number; groupTypeIndex?: number }
TaxonomicPicker(props: { groups: TaxonomicGroup[]; value?: TaxonomicItem; onPick: (item: TaxonomicItem) => void; eventNames?: string[]
  trigger: ReactElement; placeholder?: string })

// components/filter-bar.tsx (parts): one "+ Filter" for all kinds, each filter a chip that is changed or removed by a click.
FilterBar(props: { groups: TaxonomicGroup[]; filters: PropertyFilter[]; onChange: (filters: PropertyFilter[]) => void
  match?: 'AND' | 'OR'; onMatch?: (match: 'AND' | 'OR') => void; eventNames?: string[]; children?: ReactNode })

// components/table.tsx (parts), added to DataTable
rowMenu?: (row: Row) => MenuItem[]; expand?: (row: Row) => ReactNode; onRowClick?: (row: Row) => void
selection?: { selected: Set<string>; onChange: (selected: Set<string>) => void }   // with "all" and Shift for a range
columnChoice?: { key: string; defaults?: string[] }                                 // choose, order and resize; kept for each project
autoLoad?: boolean                                                                  // next page by scrolling
// components/bulk-bar.tsx (parts)
BulkBar(props: { count: number; onClear: () => void; children: ReactNode })
// components/tag-editor.tsx (parts): suggests the tags of the project.
TagEditor(props: { tags: string[]; onChange: (tags: string[]) => Promise<unknown>; canEdit?: boolean })
// components/toast.tsx (parts)
toast.undo(message: string, undo: () => Promise<unknown>): void

// features/persons/person-card.tsx (people): a name that opens a card with properties, link, recordings.
PersonName(props: { person?: { id?: string; distinctId: string; properties?: Record<string, unknown> }; plain?: boolean })
// features/replay/recording-dialog.tsx (replay): plays over the page. The button is off with a reason when there is no recording.
RecordingButton(props: { sessionId: string | undefined; at?: string; label?: string })
RecordingPlayer(props: { recordingId: string; at?: string; onNext?: () => void; compact?: boolean })
// features/replay/recordings-list.tsx (replay): list and player for a person, cohort, flag, issue.
RecordingsFor(props: { filter: { person?: string; cohort?: number; flag?: string; variant?: string; issue?: string; group?: { type: number; key: string } } })
// features/insights/links.ts (insights)
newInsightLink(teamId: number, query: object, options?: { dashboard?: number; name?: string }): string
// features/insights/add-to-dashboard.tsx (insights)
AddToDashboard(props: { insightId?: number; query?: object; name?: string; open: boolean; onClose: () => void })
// features/alerts/alert-button.tsx (web)
AlertButton(props: { insightId: number } | { source: 'errors' | 'logs' | 'surveys'; filter?: object })
// features/discussion/index.tsx (settings): comments, and the history with old and new values.
Discussion(props: { scope: string; itemId: string }), History(props: { scope: string; itemId?: string })
// app/star.tsx (shell): puts a thing into the sidebar; `useRecent` puts a page into the recent ones.
StarButton(props: { type: string; ref: string; name: string; href: string }), useRecent(type: string, ref: string, name: string): void
// app/folders.tsx (shell)
MoveToFolder(props: { type: string; ref: string; open: boolean; onClose: () => void })
```

## When a lane is done

- Every entry of its part is closed, or its status file says why not. Small and LOW entries count as well.
- Every page of its folders was compared with PostHog's layout, region by region.
- Tests are written with it: unit tests, server tests, and the e2e spec of the feature for new flows. They are not run.
- `docs/differences.md` is not edited: the status file lists the rows that go or change.
- `docs/ux/status/<lane>.md` has: each entry with "done", "partly" or "not" and one line; the pages compared, and what still differs there; "Wanted from others";
  changes of the API; what is likely to break when it is compiled.
- Everything is committed in small commits and pushed to `ux/<lane>`. Never to `master`.
