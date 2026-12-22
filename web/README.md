# Web app

React app that is built into the server binary. Never run `vite dev`: build it and test the output.

| | |
|---|---|
| `src/router.tsx` | puts the routes of all features together |
| `src/app/` | frame: parent routes, navigation, switcher, command palette, session, theme |
| `src/components/` | design system; one file per component, no index file |
| `src/features/<name>/` | one folder per feature |
| `src/api/` | `request.ts` for endpoints without types yet, `client.ts` for generated ones, `event-stream.ts` |
| `src/lib/` | date ranges, formatting, clipboard |
| `src/charts/` | charts; owned by another lane |
| `src/testing/` | fake server and render helpers, never in the built app |
| `e2e/` | Playwright against the built app |

## Commands
From the repository root (see [dev-machine.md](../docs/dev-machine.md)):

    wsl -d rewrite -e dev run f . -- bash -c 'cd web && pnpm check && pnpm lint && pnpm test && pnpm build && pnpm e2e'

`pnpm e2e` tests what is in `dist`, so build first. It uses ports 20500 to 20505; in another lane set
`E2E_PORT`. Screenshots are in `e2e/screenshots`, which the next sync deletes: copy them out in the
same command.

## Add to a feature
Touch only `src/features/<name>/`. Each folder is already wired up and has:

| File | |
|---|---|
| `routes.tsx` | exports `routes`, hanging on `projectRoute`; pages are lazy |
| `nav.ts` | exports `nav`: entries in the sidebar, and `commands` for the command palette |
| `api.ts` | types, queries and calls. The only file that knows paths and shapes |
| `mock.ts` | exports `mock`: the same endpoints in the fake server |
| `*-page.tsx`, `*.test.tsx` | pages and tests |

A new folder also needs one line each in `router.tsx`, `app/nav.ts` and `testing/features.ts`.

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

Once the endpoint is in the OpenAPI document, only the bodies of these functions change to `api.GET(...)`.

`mock.ts`

```ts
export const mock: MockFeature = () => {
  const items: Annotation[] = [{ id: 1, content: 'Release 2.0' }]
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

In `e2e/<name>.spec.ts`, import `test` from `./fixtures` and call `checkPage('name')` in each state worth
seeing. It takes a screenshot, runs axe, and fails if the page scrolls sideways. Every test runs in light
and dark, at 1440 and 390 px. Look at the screenshots.

## Rules
- **Colours** are tokens in `styles.css`: `bg-surface`, `text-muted`, `border-line`. Never raw colours.
  They switch with the theme by themselves, so there is no `dark:`.
- Text is `text-sm` (13 px) by default. One `variant="primary"` button per view.
- **Project id**: `useTeamId()`. It is the id of the environment, and in every address. It goes into every
  query key. `useCurrentProject()` also gives names, time zone and `isAdmin`.
- Dates and times of events are in `team.timezone`, never in that of the browser.
- **State that someone may want to share** (filters, tabs, date range) goes into the address with
  `validateSearch`. Return every key, with `undefined` for a bad value: the router keeps the unchecked one
  otherwise.
- **Every view of data** has a loading, an empty and an error state. `DataTable` has all three.
- Errors from the server go to `<Form error>`, which shows them at the field in `attr`. Outside of forms use
  `ErrorState`, or `toast.error` after an action.
- Ask with `ConfirmDialog` before destroying something, and say what is lost.
- Icons are from `lucide-react`, imported by name, with `aria-hidden`. A button with only an icon is an
  `IconButton`.
- Links use `Link` or `LinkButton` with `to` and `params`, never text put together by hand.
- **Heavy libraries** load with the page that needs them. Never import them in `routes.tsx`, `nav.ts` or `app/`.
- Child environments show the dashboards and insights of the project's main team. The server does this;
  still use the id from the address.

## Components
| | |
|---|---|
| Actions | `Button`, `IconButton`, `LinkButton`, `Menu` with `MenuItem`, `MenuLink`, `MenuChoice` |
| Input | `Form`, `Field`, `TextField`, `Input`, `TextArea`, `PasswordInput`, `Select`, `Combobox`, `MultiCombobox`, `Switch`, `Checkbox` |
| Analytics | `DateRangePicker`, `PropertyFilterEditor`, `CodeEditor` (SQL, loads on first use) |
| Overlays | `Dialog`, `ConfirmDialog`, `Popover`, `Tooltip`, `toast` |
| Content | `PageHeader`, `Panel`, `Tabs`, `DataTable`, `Badge`, `Banner`, `CodeBlock`, `CopyField`, `CopyButton`, `TimeAgo`, `Kbd` |
| States | `EmptyState`, `ErrorState`, `LoadingState`, `Skeleton` |

- `DataTable` sorts by itself, or lets the server sort with `sort` and `onSortChange`. With `height` it draws
  only the visible rows. Use that from about 200 rows.
- `DateRangePicker` works on `{ date_from, date_to }` in PostHog's format (`-7d`, `-1mStart`, `2026-12-01`).
- `PropertyFilterEditor` works on PostHog's filter objects and has all its operators. Rows can be unfinished,
  so send `filters.filter(isComplete)`. `types` limits what can be picked; feature flags use
  `['person', 'group', 'cohort', 'flag']`. Kinds it cannot edit, such as `hogql`, are shown and kept.

Installed for features, not used yet: `react-grid-layout` (dashboards), `@rrweb/replay` (replay).

## Assumed API
The server side of accounts is being built. These shapes follow PostHog and live in
`features/auth/api.ts`, `features/settings/api.ts`, `features/events/api.ts` and
`components/property-filter/api.ts`. `:id` of a project is the id of the environment. Lists are
`{ count, next, previous, results }` unless marked with []. Errors are `ErrorBody` from `core::error`.

| Endpoint | Body → answer |
|---|---|
| `GET /_preflight/` | → `{ initiated, email_service_available }`. Public |
| `POST /api/signup/` | `{ first_name, email, password, organization_name }`. Signs in |
| `POST /api/login/` | `{ email, password }`. 401 with code `2fa_required` if a second factor is needed |
| `POST /api/login/token/` | `{ token }`: a code or a backup code |
| `POST /logout/` | |
| `POST /api/reset/` | `{ email }`. Same answer for unknown addresses |
| `GET /api/reset/:userUuid/?token=` | 4xx if the link is not valid |
| `POST /api/reset/:userUuid/` | `{ token, password }` |
| `GET /api/signup/:token/` | → `{ target_email, organization_name }`, 4xx if not valid |
| `POST /api/signup/:token/` | `{ first_name, password }`, or nothing when signed in. Signs in |
| `GET /api/users/@me/` | → `Me` in `features/auth/api.ts`. 401 without a session |
| `PATCH /api/users/@me/` | `{ first_name, last_name }`, `{ current_password, password }`, `{ set_current_team }` or `{ set_current_organization }` → `Me` |
| `GET /api/users/@me/login_sessions/` | → [`{ id, created_at, last_activity, device, is_current }`] |
| `DELETE /api/users/@me/login_sessions/:id/`, `POST .../revoke_others/` | |
| `GET /api/users/@me/two_factor_status/` | → `{ is_enabled, backup_codes_remaining }` |
| `GET .../two_factor_start_setup/` | → `{ secret }` in base32 |
| `POST .../two_factor_validate/` | `{ token }` |
| `POST .../two_factor_backup_codes/`, `POST .../two_factor_disable/` | → `{ backup_codes }`; nothing |
| `GET`, `POST /api/personal_api_keys/`, `DELETE .../:id/` | `{ label, scopes }` → key with `value`, once. The list is [] |
| `GET`, `PATCH`, `DELETE /api/projects/:id/` | `{ id, name, api_token, timezone, week_start_day, anonymize_ips, app_urls }` |
| `PATCH /api/projects/:id/reset_token/` | → project |
| `GET`, `POST /api/projects/:id/project_secret_api_keys/`, `DELETE .../:key/` | as personal keys |
| `POST /api/organizations/:id/projects/` | `{ name }` → `{ id, name }`; the first environment has the same id |
| `PATCH`, `DELETE /api/organizations/:id/` | `{ name, enforce_2fa }` |
| `GET /api/organizations/:id/members/`, `PATCH`, `DELETE .../:userUuid/` | `{ level }` with 1, 8 or 15 |
| `GET`, `POST /api/organizations/:id/invites/`, `DELETE .../:id/` | `{ target_email, level }` |
| `GET /api/projects/:id/live_events/?event=&distinct_id=` | server-sent events: `{ uuid, event, distinct_id, timestamp, properties }` |
| `GET /api/projects/:id/property_definitions/?type=&search=&group_type_index=` | → `{ id, name, property_type }` |
| `GET /api/projects/:id/{events,persons}/values/`, `.../groups/property_values/` `?key=&value=` | → `{ results: [{ name }] }` |
| `GET /api/projects/:id/groups_types/` | → [`{ group_type, group_type_index, name_singular, name_plural }`] |

Different from PostHog:
- `POST .../invites/` answers with a `token`, once. The link is `/signup/<token>`. In PostHog the id is the
  secret; our database keeps only a hash of the link.
- `set_current_team` also changes the organisation, and answers 4xx without access.
- Live events come from this server with the session cookie. PostHog has a separate service.
- `/logout/` takes only `POST`.
