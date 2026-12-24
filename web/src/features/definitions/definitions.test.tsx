import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, setLevel } from '@/testing/world'

import { withDropped } from './api'
import { toExample } from './event-properties'
import { linkTo } from './references'

const EVENTS = '/project/1/data-management/events'
const ORDER = `${EVENTS}/event-order%20placed`

test('edits an event next to the list', async () => {
  const { user, world } = renderApp(EVENTS)
  await user.click(await screen.findByRole('button', { name: 'Edit order placed' }))
  const panel = within(await screen.findByRole('dialog', { name: /order placed/i }))
  await user.type(panel.getByLabelText('Description'), 'After the payment')
  await user.type(panel.getByRole('combobox', { name: 'Tags' }), 'shop{Enter}')
  await user.click(panel.getByRole('combobox', { name: 'Status' }))
  await user.click(await screen.findByRole('option', { name: /^Verified/ }))
  await user.click(panel.getByRole('button', { name: 'Save' }))
  expect(await screen.findByText('After the payment')).toBeTruthy()
  expect(sent(world, 'PATCH', '/api/projects/1/event_definitions/event-order%20placed/')).toEqual([
    { description: 'After the payment', tags: ['shop'], verified: true, hidden: false },
  ])
})

test('filters events, and keeps that in the address', async () => {
  const { user, router } = renderApp(`${EVENTS}?only=event_custom`)
  expect(await screen.findByRole('link', { name: 'order placed' })).toBeTruthy()
  expect(screen.queryByRole('button', { name: 'Edit $pageview' })).toBeNull()
  await user.type(screen.getByLabelText('Search for events'), 'cart')
  await waitFor(() => expect(screen.queryByRole('link', { name: 'order placed' })).toBeNull())
  expect(await screen.findByRole('link', { name: 'added to cart' })).toBeTruthy()
  expect(router.state.location.search).toEqual({ q: 'cart', only: 'event_custom' })
})

test('filters by tags and sorts on the server', async () => {
  const { user, world } = renderApp(EVENTS)
  await user.click(await screen.findByRole('button', { name: 'Tags: Any tags' }))
  await user.click(await screen.findByRole('checkbox', { name: 'growth' }))
  await waitFor(() => expect(world.requests.some(({ query }) => new URLSearchParams(query).get('tags') === '["growth"]')).toBe(true))
  await user.keyboard('{Escape}')
  await user.click(screen.getByRole('button', { name: 'Last seen' }))
  await waitFor(() => expect(world.requests.some(({ query }) => query.includes('ordering=last_seen_at'))).toBe(true))
})

test('creates an event before it was sent', async () => {
  const { user, world, router } = renderApp(EVENTS)
  await user.click(await screen.findByRole('button', { name: 'Create event' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Create event' }))
  await user.type(dialog.getByLabelText('Event name'), 'order placed')
  expect(await dialog.findByRole('link', { name: 'View existing event' })).toBeTruthy()
  expect(dialog.getByRole<HTMLButtonElement>('button', { name: 'Create event' }).disabled).toBe(true)
  await user.clear(dialog.getByLabelText('Event name'))
  await user.type(dialog.getByLabelText('Event name'), 'signed up')
  await user.click(dialog.getByRole('button', { name: 'Create event' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/data-management/events/event-signed up'))
  expect(sent(world, 'POST', '/api/projects/1/event_definitions/')).toEqual([{ name: 'signed up', description: '', tags: [] }])
})

test('changes several events at once', async () => {
  const { user, world } = renderApp(EVENTS)
  const row = await screen.findByRole('row', { name: /order placed/ })
  await user.click(within(row).getByRole('checkbox'))
  await user.click(screen.getByRole('button', { name: 'Bulk edit' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Verify' }))
  const path = '/api/projects/1/event_definitions/bulk_update/'
  await waitFor(() => expect(sent(world, 'POST', path)).toEqual([{ ids: ['event-order placed'], verified: true }]))
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Bulk edit' })).toBeNull())

  await user.click(within(await screen.findByRole('row', { name: /added to cart/ })).getByRole('checkbox'))
  await user.click(screen.getByRole('button', { name: 'Bulk edit' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Update tags' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Update tags for 1 item' }))
  await user.type(dialog.getByRole('combobox', { name: 'Tags' }), 'shop{Enter}')
  await user.click(dialog.getByRole('button', { name: 'Update tags' }))
  await waitFor(() => expect(sent(world, 'POST', path)[1]).toEqual({ ids: ['event-added to cart'], tags_action: 'add', tags: ['shop'] }))
})

test('the page of an event has its properties, its uses and its events', async () => {
  const { user } = renderApp(EVENTS)
  await user.click(await screen.findByRole('link', { name: 'order placed' }))
  expect(await screen.findByRole('heading', { level: 1, name: /order placed/ })).toBeTruthy()
  const properties = within(await screen.findByRole('table', { name: 'Properties of order placed' }))
  expect(await properties.findByRole('row', { name: /amount.*Numeric.*42/ })).toBeTruthy()
  const insight = await screen.findByRole('link', { name: 'Orders per day' })
  expect(insight.getAttribute('href')).toBe('/project/1/insights/abc12345')
  expect(screen.getByRole('link', { name: 'Tell the shop' })).toBeTruthy()
  expect(screen.getByRole('link', { name: 'New destination' }).getAttribute('href')).toMatch(/destinations\/new\?event=order(\+|%20)placed$/)
  expect(screen.getByText('30 day queries').closest('div')?.textContent).toContain('1,204')
  expect(await screen.findByRole('table', { name: 'Matching events' })).toBeTruthy()
  expect(screen.getByRole('link', { name: 'View recordings' }).getAttribute('href')).toContain('/project/1/replay?events=')
})

test('sets the owner and the primary property of an event', async () => {
  const { user, world } = renderApp(`${ORDER}?edit=true`)
  const panel = within(await screen.findByRole('dialog', { name: /order placed/i }))
  await user.click(panel.getByRole('combobox', { name: 'Owner' }))
  const [, first] = await screen.findAllByRole('option')
  if (!first) throw new Error('There are no members.')
  await user.click(first)
  await user.click(panel.getByRole('button', { name: 'Primary property: none' }))
  await user.click(await screen.findByRole('option', { name: /amount/i }))
  await user.click(panel.getByRole('button', { name: 'Save' }))
  const path = '/api/projects/1/event_definitions/event-order%20placed/'
  await waitFor(() => expect(sent(world, 'PATCH', path)[0]).toMatchObject({ owner: expect.any(Number) as number, primary_property: 'amount' }))
  await waitFor(() => expect(screen.queryByText('No owner')).toBeNull())
})

test('some events have a primary property from the start', async () => {
  renderApp(`${EVENTS}/event-%24pageview`)
  expect(await screen.findByText('Built-in')).toBeTruthy()
  expect(screen.getByText('No owner')).toBeTruthy()
})

test('an event that is gone', async () => {
  renderApp(`${EVENTS}/gone`)
  expect(await screen.findByRole('heading', { name: 'Event not found' })).toBeTruthy()
})

test('sets how the values of a property are read', async () => {
  const { user, world } = renderApp('/project/1/data-management/properties?of=person')
  await user.click(await screen.findByRole('button', { name: 'Edit plan' }))
  await user.click(await screen.findByLabelText('Property type'))
  await user.click(await screen.findByRole('option', { name: 'Not known' }))
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() =>
    expect(sent(world, 'PATCH', '/api/projects/1/property_definitions/person-plan/')[0]).toMatchObject({ property_type: null }),
  )
})

test('properties of a group type, whose number is in the address', async () => {
  const { world } = renderApp('/project/1/data-management/properties?of=0')
  expect(await screen.findByRole('link', { name: 'industry' })).toBeTruthy()
  expect(world.requests.some(({ query }) => query.includes('type=group') && query.includes('group_type_index=0'))).toBe(true)
})

test('deletes a definition, and says when that is refused', async () => {
  const { user, world, router } = renderApp(ORDER)
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  world.intercept = ({ method }) => (method === 'DELETE' ? fail(403, 'permission_denied', 'Not allowed.') : undefined)
  await user.click(dialog.getByRole('button', { name: 'Delete definition' }))
  expect(await dialog.findByText('Not allowed.')).toBeTruthy()
  world.intercept = null
  await user.click(dialog.getByRole('button', { name: 'Delete definition' }))
  await waitFor(() => expect(router.state.location.pathname).toBe(EVENTS))
  await waitFor(() => expect(screen.queryByRole('link', { name: 'order placed' })).toBeNull())
  expect(sent(world, 'PATCH', '/api/environments/1/')).toEqual([])
})

test('deletes a definition and drops its events', async () => {
  const { user, world } = renderApp(ORDER)
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  const dialog = within(await screen.findByRole('alertdialog'))
  expect(dialog.queryByRole('status')).toBeNull()
  await user.click(dialog.getByRole('radio', { name: 'Delete and stop ingesting' }))
  expect((await dialog.findByText(/^In the last 24 hours/)).textContent).toMatch(/had this name/)
  await user.click(dialog.getByRole('button', { name: 'Delete and drop events' }))
  await waitFor(() => expect(sent(world, 'DELETE', '/api/projects/1/event_definitions/event-order%20placed/')).toHaveLength(1))
  const rule = { type: 'condition', field: 'event_name', operator: 'exact', value: 'order placed' }
  expect(sent(world, 'PATCH', '/api/environments/1/')).toEqual([{ settings: { event_filter: { type: 'or', children: [rule] } } }])
})

test('only admins, and only their own events, can be dropped', async () => {
  const { user } = renderApp(ORDER, (world) => setLevel(world, 1))
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  expect(within(await screen.findByRole('alertdialog')).queryByRole('radio')).toBeNull()
})

test('a rule for one more event keeps the others', () => {
  const rule = (value: string) => ({ type: 'condition', field: 'event_name', operator: 'exact', value }) as const
  expect(withDropped(null, 'a')).toEqual({ type: 'or', children: [rule('a')] })
  expect(withDropped(rule('a'), 'b')).toEqual({ type: 'or', children: [rule('a'), rule('b')] })
  expect(withDropped({ type: 'or', children: [rule('a')] }, 'a')).toEqual({ type: 'or', children: [rule('a')] })
  const both = { type: 'and', children: [rule('a')] } as const
  expect(withDropped({ ...both, children: [...both.children] }, 'b')).toEqual({ type: 'or', children: [both, rule('b')] })
})

test('shows examples and links', () => {
  expect(toExample(0)).toBe('0')
  expect(toExample(false)).toBe('false')
  expect(toExample('')).toBeNull()
  expect(toExample({ a: 1 })).toBe('{"a":1}')
  expect(toExample('x'.repeat(100))).toHaveLength(81)
  const base = { name: '', created_by: null, created_at: '', short_id: null }
  expect(linkTo({ ...base, type: 'insight', id: '1', short_id: 'abc', team_id: 7 }, 1).to).toBe('/project/7/insights/abc')
  expect(linkTo({ ...base, type: 'cohort', id: '4', team_id: null }, 1).to).toBe('/project/1/cohorts/4')
})
