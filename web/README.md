# Web app

React app that is built into the server binary. Never run `vite dev`: build it and test the output.

| | |
|---|---|
| `src/router.tsx` | puts the routes of all features together |
| `src/app/` | frame: parent routes, navigation, switcher, command palette, session, theme |
| `src/components/` | design system; one file per component, no index file |
| `src/features/<name>/` | one folder per feature |
| `src/api/` | `client.ts` for endpoints in the OpenAPI document, `request.ts` for the others, `mutation.ts`, `event-stream.ts` |
| `src/lib/` | date ranges, formatting, search parameters, edits, clipboard |
| `src/charts/` | charts, exported by `index.ts`; import from `@/charts` only in lazy pages |
| `src/testing/` | fake server and render helpers, never in the built app |
| `e2e/` | Playwright against the built app |

## Commands
From the repository root (see [dev-machine.md](../docs/dev-machine.md)):

    wsl -d rewrite -e dev run f . -- bash -c 'cd web && pnpm check && pnpm lint && pnpm test && pnpm build && pnpm e2e'

`pnpm e2e` tests what is in `dist`, so build first. On Linux the browsers get a network of their own
(`e2e/run.sh`): Chrome otherwise drops requests with `ERR_NETWORK_CHANGED` when another lane starts a container.
That also keeps ports from clashing between lanes. Without it, set `E2E_PORT` in other lanes than `f`.
Pass arguments on, such as `pnpm e2e live --project light-390`. Screenshots are in `e2e/screenshots`, which the
next sync deletes: copy them out in the same command.

## Add to a feature
Touch only `src/features/<name>/`. Each folder is already wired up and has:

| File | |
|---|---|
| `routes.tsx` | exports `routes`, hanging on `projectRoute`; pages are lazy |
| `nav.ts` | exports `nav`: entries in the sidebar, and `commands` for the command palette |
| `api.ts` | types, queries and calls. The only file that knows paths and shapes |
| `mock.ts` | exports `mock`: the same endpoints in the fake server |
| `*-page.tsx`, `*.test.tsx` | pages and tests |

| `redirects.ts` | optional: old PostHog addresses |
| `*.gallery.tsx` | optional: examples for the browser tests, see below |

All of these are found by their names, so a new folder needs no line in any shared file. If you feel that you
have to edit `router.tsx`, `app/`, `testing/`, `styles.css` or `e2e/gallery/` to add a feature, something is
missing there: say so. Styles that Tailwind cannot do go into a `.css` file that the page imports.

`nav.ts` says where the entry stands: `section` and `order`, in steps of 10.

### Example
`api.ts`

```ts
export interface Annotation { id: number; content: string }

export const annotationsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['annotations', teamId],
    queryFn: ({ signal }) =>
      request<Page<Annotation>>('GET', projectPath(teamId, 'annotations/'), { signal }),
  })

export const createAnnotation = (teamId: number, body: { content: string }) =>
  request<Annotation>('POST', projectPath(teamId, 'annotations/'), { body })
```

Once the endpoint is in the OpenAPI document, only the bodies of these functions change, to
`unwrap(api.GET('/api/...', { params, signal }))`. The version in `app/account-menu.tsx` does this already.
Both ways throw an `ApiError` for every answer that is not 2xx.

`mock.ts`

```ts
/** Tests can look at this and change it: `annotations(world).items`. */
export const annotations = mockState(() => ({ items: [{ id: 1, content: 'Release 2.0' }] as Annotation[] }))

export const mock: MockFeature = (world) => {
  const { items } = annotations(world)
  return {
    'GET /api/projects/:team/annotations/': () => page(items),
    'POST /api/projects/:team/annotations/': ({ body }) => {
      if (body.content === '') throw fail(400, 'required', 'Write something.', 'content')
      const item = { id: items.length + 1, content: String(body.content) }
      items.push(item)
      return item
    },
  }
}
```

`routes.tsx`

```tsx
const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'annotations',
  component: lazyRouteComponent(() => import('./annotations-page'), 'AnnotationsPage'),
})

export const routes = [list] as const

// Tells the type of links about these pages.
declare module '@/app/routes' {
  interface FeatureRoutes {
    annotations: typeof routes
  }
}
```

`annotations-page.tsx`

```tsx
export function AnnotationsPage() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const annotations = useQuery(annotationsQuery(teamId))
  const create = useMutation({
    mutationFn: (body: { content: string }) => createAnnotation(teamId, body),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ['annotations', teamId] })
      toast.success('Annotation added')
    },
  })
  return (
    <>
      <PageHeader title="Annotations" />
      <Form<{ content: string }> onSubmit={create.mutate} error={create.error}>
        <TextField label="Note" name="content" />
        <Button type="submit" variant="primary" loading={create.isPending}>Add</Button>
      </Form>
      <DataTable
        label="Annotations"
        columns={[{ id: 'content', header: 'Note', cell: (row) => row.content, sortValue: (row) => row.content }]}
        rows={annotations.data?.results}
        rowKey={(row) => row.id}
        error={annotations.error}
        onRetry={() => void annotations.refetch()}
      />
    </>
  )
}
```

`annotations.test.tsx`

```tsx
test('adds a note', async () => {
  const { user } = renderApp('/project/1/annotations')
  await user.type(await screen.findByLabelText('Note'), 'Price change')
  await user.click(screen.getByRole('button', { name: 'Add' }))
  expect(await screen.findByRole('cell', { name: 'Price change' })).toBeTruthy()
})
```

`renderApp(path, (world) => ...)` opens the whole app on the fake server. The second argument changes
who is signed in, their role and their projects. `renderWithData` renders one component.

A list that comes in pages: `cursorPage(request, items, 50)` in the mock. Queries: the mock of a feature adds
`answerQueries(world, 'insights', { TrendsQuery: (query) => ({ results }) })` from `testing/query.ts`, and returns
`undefined` for queries of other features. A test can set `queryAnswers(world).kinds.TrendsQuery`.

A `<name>.gallery.tsx` with a default export is the page `/gallery/<name>` for Playwright, which also takes a
picture of it by itself.

In `e2e/<name>.spec.ts`, import `test` from `./fixtures` and call `checkPage('name')` in each state worth
seeing. It takes a screenshot, runs axe, and fails if the page scrolls sideways. Every test runs in light
and dark, at 1440 and 390 px. Look at the screenshots. The test server
sends the Content-Security-Policy of the real one, so what it forbids fails the test.

## Rules
- **Colours** are tokens in `styles.css`: `bg-surface`, `text-muted`, `border-line`. Never raw colours.
  They switch with the theme by themselves, so there is no `dark:`.
- Text is `text-sm` (13 px) by default. One `variant="primary"` button per view.
- **Project id**: `useTeamId()`. It is the id of the environment, and in every address. It goes into every
  query key. `useCurrentProject()` also gives names, time zone, and `isProjectAdmin`
  for changes in the project or `isAdmin` for the organisation.
- Dates and times of events are in `team.timezone`, never in that of the browser.
- **State that someone may want to share** (filters, tabs, date range) goes into the address with
  `validateSearch`, with `searchText`, `searchNumber`, `searchOneOf` and the others in `lib/search.ts`. Return
  every key: the router keeps the unchecked value of a missing one.
- **Old PostHog addresses** go into `features/<name>/redirects.ts`.
- **Every view of data** has a loading, an empty and an error state. `DataTable` has all three.
- Errors from the server go to `<Form error>`, which shows them at the field in `attr`. Outside of forms use
  `ErrorState`, or `toast.error` after an action.
- Ask with `ConfirmDialog` before destroying something, and say what is lost.
- Icons are from `lucide-react`, imported by name, with `aria-hidden`. A button with only an icon is an
  `IconButton`.
- **Mutations**: `useMutation` from `@/api/mutation`, which sends the same thing only once at a time.
- **An ended session** needs no code. The request waits while a dialog asks to sign in again, then goes on.
- **Forms that change something** use `useEdits(saved)`: send only `changed`, or the edits of a colleague are
  undone. Put `<UnsavedGuard when={isDirty} />` next to them. Give a form a `key` with the id of what it edits.
- **Queries**: `useQueryRun(teamId, { query })`, shown with `QueryView`. It stops the query on the server when
  the query changes, the page closes or someone presses Stop, and keeps the last result until the next one is
  there. Pass `null` while the query is not finished. `refreshQuery` is for "refresh all".
- **Long lists**: `usePages(key, path, query)` gives `rows` and `more` for `DataTable`.
- **Faults** stay in their `Panel`. Put an `ErrorBoundary` around parts that are in no panel.
- **Details of a row**: `rowLink` puts the id into the address, and `SidePanel` shows it with `contentKey`.
- **Search while typing**: `useSettled(text)` before it goes into a query key.
- Secrets that are shown once: `gcTime: 0` on the mutation, `closable={!isPending}` while they are made, and
  `sticky` on the dialog that shows them.
- Links use `Link` or `LinkButton` with `to` and `params`, never text put together by hand.
- **Heavy libraries** load with the page that needs them. Never import them in `routes.tsx`, `nav.ts` or `app/`.
- Child environments show the dashboards and insights of the project's main team. The server does this;
  still use the id from the address.

## Components
| | |
|---|---|
| Actions | `Button`, `IconButton`, `LinkButton`, `Menu` with `MenuItem`, `MenuLink`, `MenuChoice` |
| Input | `Form`, `Field`, `TextField`, `Input`, `TextArea`, `PasswordInput`, `Select`, `Combobox`, `MultiCombobox`, `Switch`, `Checkbox`, `RadioGroup` |
| Analytics | `DateRangePicker`, `PropertyFilterEditor`, `FilterGroupsEditor`, `EventPicker`, `SeriesEditor`, `BreakdownPicker`, `QueryView`, `CodeEditor` (SQL, loads on first use) |
| Overlays | `SidePanel`, `Dialog`, `ConfirmDialog`, `Popover`, `Tooltip`, `toast` |
| Content | `PageHeader`, `Panel`, `Tabs`, `DataTable`, `Badge`, `Banner`, `CodeBlock`, `CopyField`, `CopyButton`, `TimeAgo`, `Kbd` |
| States | `EmptyState`, `ErrorState`, `LoadingState`, `Skeleton` |

- `DataTable` sorts by itself, or lets the server sort with `sort` and `onSortChange`. With `height` it draws
  only the visible rows. Use that from about 200 rows.
- `belowOnPhone` moves a column below the first one on phones. Leave the name, one value and the buttons.
- `DateRangePicker` works on `{ date_from, date_to }` in PostHog's format (`-7d`, `-1mStart`, `2026-12-01`).
- `PropertyFilterEditor` works on PostHog's filter objects and has all its operators. Rows can be unfinished,
  so send `filters.filter(isComplete)`. `types` limits what can be picked; feature flags use
  `['person', 'group', 'cohort', 'flag']`. Kinds it cannot edit, such as `hogql`, are shown and kept.
- `FilterGroupsEditor` works on `toGroups(query.properties)`. Send `completeGroups(groups)`.
- `SeriesEditor` works on `series` of a query. `math` is what can be counted: `trends`, `stickiness`, `funnel` or
  `none`. Run the query when `series.every(isSeriesComplete)`, with `completeSeries(series)`.
- Save what the editors give, and run only `complete...` of it.
- `BreakdownPicker` works on `breakdownFilter`. With `max={1}` it writes the form that funnels need.

Installed for features, not used yet: `react-grid-layout` (dashboards), `@rrweb/replay` (replay).

## API shapes
Accounts, projects and keys follow the accounts lane (branch `t3/accounts-and-access`), which merges first.
The types in `features/auth/api.ts` and `features/settings/api.ts` are written by hand and were checked against
its generated `schema.d.ts` at 648c0a1: every path, request and answer fits. The later parts, confirming an address
and the choices when resetting a password, were written from its Rust types at 1ce7205. After the merge, replace the bodies
of those functions with the generated client. Only `ingested_event` below is not in it.
Errors are `ErrorBody` from `core::error`; `attr` names the field.

`POST /api/environments/:id/query/` follows the query lane (branch `t3/hogql-query-engine`), read from its `http.rs`.

No server exists yet for the following, which are assumptions. `:id` is the id in the page address, that of the
environment. Lists are `{ count, next, previous, results }`.

| Endpoint | Answer |
|---|---|
| `GET /api/projects/:id/live_events/?event=&distinct_id=` | server-sent events, each `{ uuid, event, distinct_id, timestamp, properties }`; session cookie; at least a comment every 20 s, as the app reconnects after 60 s of silence |
| `GET /api/projects/:id/property_definitions/?type=&search=&group_type_index=&limit=` | list of `{ id, name, property_type }` |
| `GET /api/projects/:id/events/values/`, `.../persons/values/`, `.../groups/property_values/` with `?key=&value=` | `{ results: [{ name }] }` |
| `GET /api/projects/:id/groups_types/` | array of `{ group_type, group_type_index, name_singular, name_plural }` |
| `GET /api/projects/:id/event_definitions/?search=&limit=` and `.../actions/?search=&limit=` | lists with at least `{ id, name }`, the most used events first |
| `GET /api/projects/:id/cohorts/?search=` and `.../feature_flags/?search=` | lists with at least `{ id, name }` and `{ id, key }` |

- `ingested_event` on an environment is wished for: false until its first event. With it, a new project opens
  on the install page, which then says when events arrive. Without it, neither happens.
- `/api/projects/:id/` for data takes the environment id, as in PostHog. Only `projectPath` in
  `api/request.ts` knows this. The accounts lane itself uses `/api/environments/:id/` for environments, and
  real project ids below `/api/projects/`.
