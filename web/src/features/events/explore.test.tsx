import { screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { actionOf } from './event-menu'
import { readOrder } from './event-search'
import { DEFAULT_COLUMNS, describeElement, isAggregate, longerThan, titleOf, toEventsQuery } from './explore'
import { toCopied } from './export-menu'
import { makeEvent, makeView, savedViews, stored } from './mock'
import { readProjectColumns } from './project-columns'
import { toSql } from './to-sql'

const EXPLORE = '/project/1/activity/explore'
const queries = (world: World) =>
  sent(world, 'POST', '/api/environments/1/query/')
    .map(({ query }) => query as Record<string, unknown>)
    .filter(({ kind, where }) => kind === 'EventsQuery' && where === undefined)
const table = () => screen.findByRole('table', { name: 'Events' })
/** Without the titles. */
const rowCount = () => within(screen.getByRole('table', { name: 'Events' })).getAllByRole('row').length - 1
const button = (name: string | RegExp) => screen.findByRole('button', { name })

afterEach(() => {
  vi.restoreAllMocks()
})

test('columns have titles', () => {
  expect(DEFAULT_COLUMNS.map(titleOf)).toEqual(['Event', 'Person', 'URL / Screen', 'Library', 'Time'])
  expect(['properties.plan', 'person.properties.`with space`', 'upper(event)', 'count() -- Total'].map(titleOf)).toEqual(['plan', 'with space', 'upper(event)', 'Total'])
  expect(['count()', 'uniq(person_id)', 'argMax(event, timestamp)', 'countIf(event = 1)'].every(isAggregate)).toBe(true)
  expect(['event', 'properties.count', 'upper(event)'].some(isAggregate)).toBe(false)
})

test('a last day belongs to the range', () => {
  const filters = { event: null, action: null, properties: [], withoutTests: false, sort: null, ascending: false }
  const query = toEventsQuery({ ...filters, range: { date_from: '2026-12-01', date_to: '2026-12-02' } }, ['event'])
  expect(query).toMatchObject({ after: '2026-12-01', before: '2026-12-02 23:59:59.999999' })
  expect(toEventsQuery({ ...filters, range: { date_from: null, date_to: null } }, ['event'])).toMatchObject({ after: 'all' })
})

test('offers a longer range, up to 30 days', () => {
  const next = (date_from: string, date_to: string | null = null) => longerThan({ date_from, date_to })?.date_from
  expect(['-1h', '-24h', '-7d', '-30d', 'all'].map((from) => next(from))).toEqual(['-24h', '-7d', '-30d', undefined, undefined])
  expect(next('-1h', '2026-12-01')).toBeUndefined()
})

test('says what was clicked', () => {
  expect(describeElement('click', 'button.btn:text="Say \\"hi\\""nth-child="1";div:nth-child="2"')).toBe('clicked button with text "Say "hi""')
  expect(describeElement('submit', 'form:nth-child="1"')).toBe('submitted form')
  expect(describeElement('click', '')).toBeUndefined()
})

test('an action finds events like this one', () => {
  expect(actionOf({ event: '$pageview', properties: { $current_url: 'https://a.example/cart?x=1' }, elements_chain: '' })).toEqual({
    name: 'Pageview on /cart',
    steps: [{ event: '$pageview', url: 'https://a.example/cart?x=1', url_matching: 'exact' }],
  })
  expect(actionOf({ event: '$autocapture', properties: {}, elements_chain: 'a:href="/buy"text="Buy";div' }).steps).toEqual([
    { event: '$autocapture', tag_name: 'a', text: 'Buy', text_matching: 'exact', href: '/buy', href_matching: 'exact' },
  ])
  expect(actionOf({ event: 'paid', properties: {}, elements_chain: '' }).steps).toEqual([{ event: 'paid' }])
})

test('writes the query as SQL, or says that it cannot', () => {
  const filters = {
    event: "it's",
    action: null,
    properties: [{ type: 'event' as const, key: 'plan', operator: 'exact' as const, value: ['pro'] }],
    range: { date_from: '-7d', date_to: null },
    withoutTests: false,
    sort: null,
    ascending: false,
  }
  expect(toSql(filters, ['event', 'properties.$lib'])).toBe(
    ['SELECT', '  event,', '  properties.$lib AS Library', 'FROM events', "WHERE timestamp >= now() - INTERVAL 7 DAY", "  AND event = 'it\\'s'", "  AND toString(properties.plan) IN ('pro')", 'ORDER BY timestamp DESC', 'LIMIT 100'].join('\n'),
  )
  const plain = { ...filters, event: null, properties: [] }
  expect(toSql(plain, ['event', 'count()'])).toBe("SELECT\n  event,\n  count() AS Count\nFROM events\nWHERE timestamp >= now() - INTERVAL 7 DAY\nGROUP BY event\nLIMIT 100")
  expect(toSql({ ...plain, sort: 'count()' }, ['event', 'count()'])).toContain('GROUP BY event\nORDER BY count() DESC')
  // Only `EventsQuery` knows this name.
  expect(toSql(plain, DEFAULT_COLUMNS)).toContain('coalesce(person.properties.email, person.properties.name, distinct_id) AS Person')
  expect(toSql(plain, DEFAULT_COLUMNS)).not.toContain('person_display_name')
  expect(toSql({ ...filters, withoutTests: true }, ['event'])).toBeNull()
  expect(toSql({ ...filters, properties: [{ type: 'cohort', key: 'id', operator: 'in', value: 5 }] }, ['event'])).toBeNull()
})

test('reads what others have stored', () => {
  expect(readProjectColumns(['--v2:hogql', '*', 'person', 'properties.$os'])).toEqual(['person_display_name -- Person', 'properties.$os'])
  expect(readProjectColumns(['event', '$browser'])).toBeNull()
  expect(readOrder(['count() DESC'])).toEqual({ column: 'count()', ascending: false })
  expect(readOrder(['event'])).toEqual({ column: 'event', ascending: true })
  expect(readOrder(null)).toBeNull()
})

test('copies rows without running formulas', () => {
  expect(toCopied('excel', ['A', 'B'], [['=1+1', 5], ['a\tb', null]], ['A', 'B'])).toBe("A\tB\n'=1+1\t5\na b\t")
  expect(toCopied('csv', null, [['a,b', true]], ['A', 'B'])).toBe('"a,b",true')
  expect(JSON.parse(toCopied('json', null, [['x']], ['A']))).toEqual([{ A: 'x' }])
})

test('lists events of the last hour, and more of them from the last one on', async () => {
  const { user, world } = renderApp(EXPLORE)
  await table()
  await waitFor(() => expect(rowCount()).toBe(100))
  await user.click(await button('Load more'))
  await waitFor(() => expect(rowCount()).toBe(200))
  await user.click(await button('Load more'))
  expect(await screen.findByText('All 250 events')).toBeTruthy()
  const { timestamp, uuid } = makeEvent(150)
  expect(queries(world).map(({ before }) => before)).toEqual([undefined, `${timestamp}|${uuid}`, expect.any(String)])
  expect(queries(world)[0]).toMatchObject({ after: '-1h', limit: 100, orderBy: ['timestamp DESC'] })
})

test('the address has the filters, the range, the order and the columns', async () => {
  const filters = JSON.stringify([{ type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }])
  const { world } = renderApp(`${EXPLORE}?event=order%20placed&date_from=-7d&ascending=true&without_tests=true&columns=["event"]&filters=${encodeURIComponent(filters)}`)
  await table()
  await waitFor(() => expect(rowCount()).toBe(41))
  expect(queries(world)[0]).toMatchObject({
    event: 'order placed',
    after: '-7d',
    orderBy: ['timestamp ASC'],
    filterTestAccounts: true,
    properties: JSON.parse(filters) as unknown,
  })
  expect((queries(world)[0]?.select as string[]).at(-1)).toBe('event')
})

test('the title of a column sorts, adds and removes', async () => {
  const { user, router, world } = renderApp(`${EXPLORE}?action=31&action_name=Checkout`)
  await waitFor(() => expect(queries(world)[0]).toMatchObject({ actionId: 31 }))
  const head = within(await table())
  await user.click(head.getByRole('button', { name: 'Event' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Sort ascending' }))
  await waitFor(() => expect(queries(world).at(-1)).toMatchObject({ orderBy: ['event ASC'] }))
  await user.click(await button('Load more'))
  await waitFor(() => expect(queries(world).at(-1)).toMatchObject({ offset: 100, orderBy: ['event ASC'] }))
  await user.click(head.getByRole('button', { name: 'Event' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Remove column' }))
  // The order goes with it.
  await waitFor(() => expect(router.state.location.search).toMatchObject({ columns: DEFAULT_COLUMNS.slice(1) }))
  expect(router.state.location.search.sort).toBeUndefined()
})

test('a broken address does not break the page', async () => {
  renderApp(`${EXPLORE}?filters=[1]&columns={}&open=nonsense`)
  await table()
  await waitFor(() => expect(rowCount()).toBe(100))
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('rows open below themselves, several at once', async () => {
  const { user, router } = renderApp(`${EXPLORE}?event=order%20placed`)
  await table()
  const [first, second] = await screen.findAllByRole('button', { name: 'Show more' })
  await user.click(first!)
  await user.click(second!)
  expect(await screen.findAllByRole('tab', { name: 'Metadata' })).toHaveLength(2)
  await user.click(screen.getAllByRole('tab', { name: 'Metadata' })[0]!)
  expect(await screen.findByText('Event ID')).toBeTruthy()
  await user.click(screen.getAllByRole('button', { name: 'Show less' })[0]!)
  await waitFor(() => expect(screen.getAllByRole('tab', { name: 'Metadata' })).toHaveLength(1))
  await user.click((await screen.findAllByRole('button', { name: 'Filter by this amount' }))[0]!)
  await waitFor(() => expect(router.state.location.search).toMatchObject({ filters: [{ type: 'event', key: 'amount' }] }))
})

test('the menu of a row makes an action', async () => {
  const { user, world, router } = renderApp(`${EXPLORE}?event=order%20placed`)
  await user.click((await screen.findAllByRole('button', { name: 'More' }))[0]!)
  expect((await screen.findByRole('menuitem', { name: 'Try out in Insights' })).getAttribute('href')).toContain('/project/1/insights/new')
  await user.click(screen.getByRole('menuitem', { name: 'Create action from event' }))
  await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/project\/1\/actions\/\d+$/))
  expect(sent(world, 'POST', '/api/projects/1/actions/')).toEqual([{ name: 'order placed event', steps: [{ event: 'order placed' }] }])
})

test('a link shows one event', async () => {
  const { timestamp, uuid } = makeEvent(4)
  const { user, router } = renderApp(`${EXPLORE}?open=${encodeURIComponent(`${timestamp}|${uuid}`)}`)
  const panel = within(await screen.findByRole('dialog', { name: 'order placed' }))
  expect(await panel.findByRole('table', { name: 'Properties of the event' })).toBeTruthy()
  await user.click(panel.getByRole('tab', { name: 'Person' }))
  expect(await panel.findByText('team')).toBeTruthy()
  await user.click(panel.getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(router.state.location.search.open).toBeUndefined())
})

test('an event that is gone', async () => {
  const { timestamp } = makeEvent(4)
  renderApp(`${EXPLORE}?open=${encodeURIComponent(`${timestamp}|0195cccc-0000-7000-8000-999999999999`)}`)
  expect(await screen.findByText('This event was not found')).toBeTruthy()
})

test('columns can be chosen, for oneself and for everybody', async () => {
  const { user, router, world } = renderApp(EXPLORE)
  await user.click(await button('Configure columns'))
  await user.click(await button('Remove Library'))
  await user.click(await screen.findByRole('option', { name: 'amount' }))
  ;(await button('Move amount')).focus()
  await user.keyboard('{ArrowUp}')
  await user.click(screen.getByRole('checkbox', { name: 'Save as default for all project members' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  const columns = [...DEFAULT_COLUMNS.slice(0, 3), 'properties.amount', 'timestamp']
  await waitFor(() => expect(router.state.location.search).toMatchObject({ columns }))
  expect(sent(world, 'PATCH', '/api/environments/1/')).toEqual([{ settings: { live_events_columns: ['--v2:hogql', ...columns] } }])
})

test('the query comes back when the page is opened again', async () => {
  const { router } = renderApp(`${EXPLORE}?event=order%20placed&date_from=-7d`)
  await table()
  await router.navigate({ to: '/project/$teamId/activity/live', params: { teamId: 1 } })
  await screen.findByRole('heading', { level: 1, name: 'Live events' })
  await router.navigate({ to: '/project/$teamId/activity/explore', params: { teamId: 1 } })
  await waitFor(() => expect(router.state.location.search).toMatchObject({ event: 'order placed', date_from: '-7d' }))
})

test('views are saved, applied and changed', async () => {
  const { user, router, world } = renderApp(`${EXPLORE}?event=order%20placed`, (start) => {
    savedViews(start).views = [makeView('v1', { name: 'Of Ada', can_edit: false, is_shared: true, filters: { event: '$pageview' }, order_by: ['event ASC'] })]
  })
  await user.click(await button('Views'))
  await user.click(await screen.findByRole('menuitem', { name: /Create new view/ }))
  await user.type(await screen.findByLabelText('Name'), 'Orders')
  await user.click(screen.getByRole('radio', { name: 'Shared with team' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await user.click(await button('Orders'))
  await user.click(await screen.findByRole('menuitem', { name: /Of Ada/ }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ event: '$pageview', columns: ['event'], sort: 'event', ascending: true, view: 'v1' }))
  expect(sent(world, 'POST', '/api/projects/1/saved_views/')).toMatchObject([{ context: 'events', name: 'Orders', is_shared: true, filters: { event: 'order placed' }, order_by: null }])
})

test('counts events by a ready view', async () => {
  const { user, world } = renderApp(EXPLORE)
  await user.click(await button('Standard view'))
  await user.click(await screen.findByRole('menuitem', { name: 'Event counts view' }))
  await waitFor(() => expect(queries(world).at(-1)).toMatchObject({ select: ['event', 'count()'], orderBy: ['count() DESC'] }))
  await waitFor(() => expect(rowCount()).toBe(6))
  expect(screen.queryByRole('button', { name: 'Show more' })).toBeNull()
})

test('nothing found, a wrong column, and no access', async () => {
  const { user, router, world } = renderApp(EXPLORE, (start) => (stored(start).count = 0))
  expect(await screen.findByText('No events found')).toBeTruthy()
  await user.click(await button('Show last 24 hours'))
  await user.click(await button('Show last 7 days'))
  await user.click(await button('Show last 30 days'))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ date_from: '-30d' }))
  world.intercept = ({ method }) => (method === 'POST' ? fail(400, 'invalid_hogql', 'In `select`, `wrong`: There is no column `wrong`.', 'query') : undefined)
  await router.navigate({ to: '/project/$teamId/activity/explore', params: { teamId: 1 }, search: { columns: ['wrong'], event: 'a' } })
  expect(await screen.findByText('This query has a mistake')).toBeTruthy()
  world.intercept = ({ method }) => (method === 'POST' ? fail(403, 'permission_denied', 'No access.') : undefined)
  await router.navigate({ to: '/project/$teamId/activity/explore', params: { teamId: 1 }, search: { event: 'b' } })
  expect(await screen.findByText('You may not see this')).toBeTruthy()
})

test('exports with the filters of the page', async () => {
  const saved: Blob[] = []
  // The fake browser would leave the page.
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined)
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
    saved.push(blob as Blob)
    return 'blob:x'
  })
  const { user, world } = renderApp(`${EXPLORE}?event=order%20placed`)
  await table()
  await waitFor(() => expect(rowCount()).toBe(41))
  await user.click(await button('Export'))
  await user.click(await screen.findByRole('menuitem', { name: 'Export current columns' }))
  await user.click(await screen.findByRole('menuitem', { name: 'CSV' }))
  await waitFor(() => expect(saved).toHaveLength(1))
  const lines = (await saved[0]?.text())?.replace('\ufeff', '').split('\r\n') ?? []
  expect(lines[0]).toBe('Event,Person,URL / Screen,Library,Time')
  expect(lines).toHaveLength(42)
  expect(lines[1]).toContain('order placed,user-')
  expect(queries(world).at(-1)).toMatchObject({ event: 'order placed', limit: 10_000 })
  await user.click(await button('Export'))
  await user.click(await screen.findByRole('menuitem', { name: 'Export all columns' }))
  await user.click(await screen.findByRole('menuitem', { name: 'JSON' }))
  await waitFor(() => expect(saved).toHaveLength(2))
  expect((JSON.parse((await saved[1]?.text()) ?? '') as unknown[])[0]).toMatchObject({ event: 'order placed', properties: { $os: 'Windows' }, person_properties: { plan: 'team' } })
})

test('leaves out test users if that is usual in the project', async () => {
  const { user, world, router } = renderApp(EXPLORE, (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
  })
  await waitFor(() => expect(queries(world)[0]).toMatchObject({ filterTestAccounts: true }))
  await user.click(screen.getByRole('switch', { name: 'Filter out internal and test users' }))
  await waitFor(() => expect(queries(world).at(-1)).not.toHaveProperty('filterTestAccounts'))
  expect(router.state.location.search).toMatchObject({ without_tests: false })
})
