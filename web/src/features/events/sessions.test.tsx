import { screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { sessionOf, stored } from './mock'
import { formatSeconds, rangeOfSession, SESSION_DEFAULTS } from './sessions'

const SESSIONS = '/project/1/activity/sessions'
const queries = (world: World, kind: string) =>
  sent(world, 'POST', '/api/environments/1/query/')
    .map(({ query }) => query as Record<string, unknown>)
    .filter((query) => query.kind === kind)

test('reads the time from the id of a session', () => {
  const start = Date.parse('2026-12-24T12:00:00Z')
  const id = `${start.toString(16).padStart(12, '0').replace(/^(.{8})(.{4})$/, '$1-$2')}-7abc-8000-000000000000`
  expect(rangeOfSession(id)).toEqual({ after: '2026-12-23T11:00:00.000Z', before: '2026-12-26T13:00:00.000Z' })
  expect(rangeOfSession('made-by-an-app')).toEqual({ after: '-90d' })
  expect([0, 59, 60, 3725, null].map(formatSeconds)).toEqual(['0s', '59s', '1m', '1h 2m 5s', '0s'])
})

test('lists sessions, the last one first, with a link to each', async () => {
  const { user, world, router } = renderApp(SESSIONS)
  const table = within(await screen.findByRole('table', { name: 'Sessions' }))
  const last = sessionOf(249)
  const link = await table.findByRole('link', { name: last })
  expect(link.getAttribute('href')).toBe(`${SESSIONS}/${last}`)
  expect(queries(world, 'SessionsQuery')[0]).toMatchObject({ after: '-1h', orderBy: ['$end_timestamp DESC'], limit: 100, offset: 0 })
  expect((queries(world, 'SessionsQuery')[0]?.select as string[]).slice(4)).toEqual(SESSION_DEFAULTS)
  await user.click(table.getByRole('button', { name: 'Duration' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Sort ascending' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ sort: '$session_duration', ascending: true }))
  await waitFor(() => expect(queries(world, 'SessionsQuery').at(-1)).toMatchObject({ orderBy: ['$session_duration ASC'] }))
})

test('no sessions', async () => {
  renderApp(SESSIONS, (world) => (stored(world).count = 0))
  expect(await screen.findByText('No sessions found')).toBeTruthy()
  expect(await screen.findByRole('button', { name: 'Show last 24 hours' })).toBeTruthy()
})

test('the page of a session has its facts and events', async () => {
  const id = sessionOf(20)
  const { user, world } = renderApp(`${SESSIONS}/${id}`)
  expect(within(await screen.findByRole('region', { name: 'Duration' })).getByText('9s')).toBeTruthy()
  expect(await within(screen.getByRole('region', { name: 'Total events' })).findByText('10')).toBeTruthy()
  expect(await screen.findByText('No recording available for this session.')).toBeTruthy()
  const events = within(screen.getByRole('region', { name: 'Events of the session' }))
  expect(await events.findAllByRole('listitem')).toHaveLength(10)
  await user.click(events.getAllByRole('button', { name: /order placed/ })[0]!)
  expect(await events.findByRole('tab', { name: 'Raw' })).toBeTruthy()
  await user.click(events.getByRole('button', { name: 'Collapse all' }))
  await waitFor(() => expect(events.queryByRole('tab', { name: 'Raw' })).toBeNull())
  await user.click(events.getByRole('button', { name: 'Oldest first' }))
  await waitFor(() => expect(queries(world, 'EventsQuery').at(-1)).toMatchObject({ orderBy: ['timestamp DESC'], where: [`$session_id = '${id}'`] }))
  await user.click(screen.getByRole('button', { name: 'Attribution' }))
  expect(await screen.findByText('Direct')).toBeTruthy()
})

test('a session that does not exist', async () => {
  renderApp(`${SESSIONS}/0195ffff-0000-7000-8000-999999999999`)
  expect(await screen.findByText('Session not found')).toBeTruthy()
})
