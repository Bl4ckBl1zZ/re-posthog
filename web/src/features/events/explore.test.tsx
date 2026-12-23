import { screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { DEFAULT_COLUMNS, titleOf, toEventsQuery } from './explore'
import { makeEvent, stored } from './mock'

const EXPLORE = '/project/1/activity/explore'
const queries = (world: World) => sent(world, 'POST', '/api/environments/1/query/').map(({ query }) => query as Record<string, unknown>)
/** The table draws only the rows that fit, and here nothing has a size. The header counts too. */
const rowCount = () => screen.getByRole('table', { name: 'Events' }).getAttribute('aria-rowcount')

afterEach(() => {
  vi.restoreAllMocks()
})

test('columns have titles', () => {
  expect(DEFAULT_COLUMNS.map(titleOf)).toEqual(['Event', 'Person', 'URL or screen', 'Library'])
  expect(['properties.$browser', 'person.properties.`with space`', 'upper(event)'].map(titleOf)).toEqual(['$browser', 'with space', 'upper(event)'])
})

test('a last day belongs to the range', () => {
  const filters = { event: null, action: null, properties: [], withoutTests: false, sort: null, ascending: false }
  const query = toEventsQuery({ ...filters, range: { date_from: '2026-12-01', date_to: '2026-12-02' } }, ['event'])
  expect(query).toMatchObject({ after: '2026-12-01', before: '2026-12-02 23:59:59.999999' })
  expect(toEventsQuery({ ...filters, range: { date_from: null, date_to: null } }, ['event'])).toMatchObject({ after: 'all' })
})

test('lists events, and more of them from the last one on', async () => {
  const { user, world } = renderApp(EXPLORE)
  await waitFor(() => expect(rowCount()).toBe('101'))
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  await waitFor(() => expect(rowCount()).toBe('201'))
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  expect(await screen.findByText('All 250 rows')).toBeTruthy()
  const { timestamp, uuid } = makeEvent(150)
  expect(queries(world).map(({ before }) => before)).toEqual([undefined, `${timestamp}|${uuid}`, expect.any(String)])
  expect(queries(world)[0]).toMatchObject({ after: '-24h', limit: 100, orderBy: ['timestamp DESC'] })
})

test('the address has the filters, the range, the order and the columns', async () => {
  const filters = JSON.stringify([{ type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] }])
  const { world } = renderApp(
    `${EXPLORE}?event=order%20placed&date_from=-7d&ascending=true&without_tests=true&columns=["event"]&filters=${encodeURIComponent(filters)}`,
  )
  await waitFor(() => expect(rowCount()).toBe('42'))
  expect(queries(world)[0]).toMatchObject({
    select: ['uuid', 'timestamp', 'event', 'event'],
    event: 'order placed',
    after: '-7d',
    orderBy: ['timestamp ASC'],
    filterTestAccounts: true,
    properties: JSON.parse(filters) as unknown,
  })
})

test('an action, and another order', async () => {
  const { user, router, world } = renderApp(`${EXPLORE}?event=order%20placed&action=31&action_name=Checkout`)
  await waitFor(() => expect(queries(world)[0]).toMatchObject({ actionId: 31 }))
  expect(screen.getByRole('combobox', { name: 'Event or action' }).textContent).toContain('Checkout')
  await user.click(await screen.findByRole('button', { name: 'Person' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sort: 'person_display_name -- Person', ascending: true }))
  await waitFor(() => expect(queries(world).at(-1)).toMatchObject({ orderBy: ['person_display_name ASC'] }))
  await user.click(await screen.findByRole('button', { name: 'Person' }))
  await waitFor(() => expect(queries(world).at(-1)).toMatchObject({ orderBy: ['person_display_name DESC'] }))
})

test('other orders go on by counting', async () => {
  const { user, world } = renderApp(`${EXPLORE}?sort=event&ascending=true`)
  await user.click(await screen.findByRole('button', { name: 'Load more' }))
  await waitFor(() => expect(queries(world).at(-1)).toMatchObject({ offset: 100, orderBy: ['event ASC'] }))
})

test('a broken address does not break the page', async () => {
  renderApp(`${EXPLORE}?filters=[1]&columns={}&open=nonsense`)
  await waitFor(() => expect(rowCount()).toBe('101'))
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('shows an event, and filters by one of its properties', async () => {
  const { timestamp, uuid } = makeEvent(4)
  const { user, router, world } = renderApp(`${EXPLORE}?open=${encodeURIComponent(`${timestamp}|${uuid}`)}`)
  const panel = within(await screen.findByRole('dialog', { name: 'order placed' }))
  expect(within(panel.getByRole('list', { name: 'Properties of the event' })).getByText('Chrome')).toBeTruthy()
  await user.click(panel.getByRole('tab', { name: 'Person' }))
  expect(await panel.findByText('user-5@example.com')).toBeTruthy()
  await user.click(panel.getByRole('tab', { name: 'Properties' }))
  await user.click(await panel.findByRole('button', { name: 'Only events with this amount' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ filters: [{ key: 'amount', value: [40] }] }))
  await waitFor(() => expect(queries(world).at(-1)?.properties).toEqual([{ type: 'event', key: 'amount', operator: 'exact', value: [40] }]))
})

test('an event that is gone', async () => {
  const { timestamp } = makeEvent(4)
  renderApp(`${EXPLORE}?open=${encodeURIComponent(`${timestamp}|0195cccc-0000-7000-8000-999999999999`)}`)
  expect(await screen.findByText('This event was not found')).toBeTruthy()
})

test('columns can be chosen, and are kept', async () => {
  const { user, router } = renderApp(EXPLORE)
  await user.click(await screen.findByRole('button', { name: 'Columns' }))
  await user.click(await screen.findByRole('button', { name: 'Remove Library' }))
  await user.click(screen.getByRole('button', { name: 'Add Distinct ID' }))
  await user.click(screen.getByRole('button', { name: 'Move Distinct ID up' }))
  await user.type(screen.getByLabelText('Add an SQL expression'), 'upper(event) -- Loud')
  await user.click(screen.getByRole('button', { name: 'Add' }))
  await user.click(screen.getByRole('button', { name: 'Show these columns' }))
  const columns = [DEFAULT_COLUMNS[0], DEFAULT_COLUMNS[1], 'distinct_id -- Distinct ID', DEFAULT_COLUMNS[2], 'upper(event) -- Loud']
  await waitFor(() => expect(router.state.location.search).toMatchObject({ columns }))
  expect(JSON.parse(localStorage.getItem('event-columns') ?? '')).toEqual(columns)
})

test('nothing found, a wrong column, and no access', async () => {
  const empty = renderApp(EXPLORE, (world) => (stored(world).count = 0))
  expect(await screen.findByText('No events found')).toBeTruthy()
  await empty.router.navigate({ to: '/project/$teamId/activity/explore', params: { teamId: 1 }, search: { columns: ['wrong'] } })
  empty.world.intercept = () => fail(400, 'invalid_hogql', 'In `select`, `wrong`: There is no column `wrong`.', 'query')
  await empty.router.navigate({ to: '/project/$teamId/activity/explore', params: { teamId: 1 }, search: { columns: ['wrong'], event: 'a' } })
  expect(await screen.findByText('This query has a mistake')).toBeTruthy()
  empty.world.intercept = () => fail(403, 'permission_denied', 'No access.')
  await empty.router.navigate({ to: '/project/$teamId/activity/explore', params: { teamId: 1 }, search: { event: 'b' } })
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
  await waitFor(() => expect(rowCount()).toBe('42'))
  await user.click(screen.getByRole('button', { name: 'Export' }))
  await user.click(await screen.findByRole('menuitem', { name: 'CSV with these columns' }))
  await waitFor(() => expect(saved).toHaveLength(1))
  const lines = (await saved[0]?.text())?.replace('\ufeff', '').split('\r\n') ?? []
  expect(lines[0]).toBe('uuid,timestamp,Event,Person,URL or screen,Library')
  expect(lines).toHaveLength(42)
  expect(lines[1]).toContain('order placed,user-')
  expect(queries(world).at(-1)).toMatchObject({ event: 'order placed', limit: 10_000 })
  await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Export' }).disabled).toBe(false))
  await user.click(screen.getByRole('button', { name: 'Export' }))
  await user.click(await screen.findByRole('menuitem', { name: 'JSON with all properties' }))
  await waitFor(() => expect(saved).toHaveLength(2))
  expect((JSON.parse((await saved[1]?.text()) ?? '') as unknown[])[0]).toMatchObject({ event: 'order placed', properties: { $os: 'Windows' } })
})

test('leaves out test users if that is usual in the project', async () => {
  const { user, world, router } = renderApp(EXPLORE, (start) => {
    start.organizations[0]!.teams[0]!.test_account_filters_default_checked = true
  })
  await waitFor(() => expect(queries(world)[0]).toMatchObject({ filterTestAccounts: true }))
  await user.click(screen.getByRole('switch', { name: 'Leave out internal and test users' }))
  await waitFor(() => expect(queries(world).at(-1)).not.toHaveProperty('filterTestAccounts'))
  expect(router.state.location.search).toMatchObject({ without_tests: false })
})
