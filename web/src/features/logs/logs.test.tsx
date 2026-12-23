import { screen, waitFor, within } from '@testing-library/react'
import { beforeEach, expect, test, vi } from 'vitest'

import { renderApp } from '@/testing/render'

import type { Span } from './api'
import { formatNanos } from './format'
import { logs, makeLog, TRACE_ID } from './mock'
import { toTree, visible } from './tree'
import { fromView, toView } from './views'

// Lists draw only what is visible, and here nothing has a size.
beforeEach(() => {
  // Elements of happy-dom do not inherit from the global classes, but from others behind them.
  const owner = (start: object, name: string): Record<string, unknown> => {
    let found = start
    while (!Object.hasOwn(found, name)) found = Object.getPrototypeOf(found) as object
    return found as Record<string, unknown>
  }
  const element = document.createElement('div')
  vi.spyOn(owner(element, 'clientHeight'), 'clientHeight', 'get').mockReturnValue(2000)
  vi.spyOn(owner(element, 'clientWidth'), 'clientWidth', 'get').mockReturnValue(1000)
  // It would say that everything has the size 0.
  vi.spyOn(ResizeObserver.prototype, 'observe').mockImplementation(() => undefined)
  return () => vi.restoreAllMocks()
})

const table = () => screen.findByRole('table', { name: 'Logs' })

test('searches and keeps the filters in the address', async () => {
  const { user, router, world } = renderApp('/project/1/logs?levels=["error","warn"]')
  expect(await within(await table()).findByText('The cache is slow')).toBeTruthy()
  expect(screen.queryByText('GET /products/5 200')).toBeNull()
  await user.type(screen.getByLabelText('Search in messages'), 'payment')
  await waitFor(() => expect(router.state.location.search).toMatchObject({ q: 'payment', levels: ['error', 'warn'] }))
  await waitFor(() => expect(screen.queryByText('The cache is slow')).toBeNull())
  const last = world.requests.findLast(({ path }) => path.endsWith('/logs/query/'))
  expect(last?.body.query).toMatchObject({
    searchTerm: 'payment',
    severityLevels: ['error', 'warn'],
    dateRange: { date_from: '-1h', date_to: null },
  })
})

test('shows a log with its links and filters by an attribute', async () => {
  const { user, router } = renderApp('/project/1/logs')
  await within(await table()).findByText('The cache is slow')
  await user.click(within(await table()).getAllByRole('button')[0]!)
  const panel = await screen.findByRole('dialog')
  expect(within(panel).getByText(/"Payment failed"/)).toBeTruthy()
  expect(within(panel).getByRole('link', { name: TRACE_ID }).getAttribute('href')).toContain(`/traces/${TRACE_ID}`)
  expect(within(panel).getByRole('link', { name: 'Traces' }).getAttribute('href')).toContain('session=session-1')
  expect(within(panel).getByRole('link', { name: 'ann' }).getAttribute('href')).toContain('/person/ann')
  expect(within(panel).getByRole('link', { name: 'Recording' }).getAttribute('href')).toContain('/replay/session-1')
  await user.click(within(panel).getByRole('button', { name: 'Only payment.provider = stripe' }))
  await waitFor(() =>
    expect(router.state.location.search).toMatchObject({
      filters: [{ key: 'payment.provider', type: 'log_attribute', operator: 'exact', value: ['stripe'] }],
    }),
  )
  await waitFor(() => expect(screen.queryByText('The cache is slow')).toBeNull())
  await user.click(screen.getByRole('button', { name: 'Remove filter payment.provider is stripe' }))
  expect(await screen.findByText('The cache is slow')).toBeTruthy()
})

test('follows new logs, each once', async () => {
  const { user, world } = renderApp('/project/1/logs')
  await table()
  await user.click(screen.getByRole('button', { name: 'Live' }))
  expect(await screen.findByText('The cache is slow')).toBeTruthy()
  const now = new Date().toISOString()
  logs(world).logs.push(makeLog(99, { body: 'fresh', timestamp: now, observed_timestamp: now }))
  await waitFor(() => expect(screen.getAllByText('fresh')).toHaveLength(1), { timeout: 4000 })
  expect(screen.getAllByText('The cache is slow')).toHaveLength(1)
})

test('tells about a bad filter, and how to start', async () => {
  const bad = JSON.stringify([{ key: 'a', type: 'log_attribute', operator: 'regex', value: ['(['] }])
  renderApp(`/project/1/logs?filters=${encodeURIComponent(bad)}`)
  expect(await screen.findByText('The regular expression is not valid.')).toBeTruthy()
})

test('shows how to send the first logs', async () => {
  renderApp('/project/1/logs', (world) => (logs(world).logs = []))
  expect(await screen.findByText('Send your first logs')).toBeTruthy()
})

test('saves a view and opens it again', async () => {
  const { user, router } = renderApp('/project/1/logs?levels=["error"]')
  await user.click(await screen.findByRole('button', { name: 'Views' }))
  await user.click(await screen.findByRole('button', { name: 'Save current filters' }))
  await user.type(await screen.findByLabelText('Name'), 'Errors')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(screen.queryByLabelText('Name')).toBeNull())
  await router.navigate({ to: '/project/$teamId/logs', params: { teamId: 1 } })
  await user.click(screen.getByRole('button', { name: 'Views' }))
  await user.click(await screen.findByRole('button', { name: 'Errors' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ levels: ['error'] }))
})

test('lists traces and shows the spans of one', async () => {
  const { user, router } = renderApp('/project/1/traces')
  const row = await screen.findByRole('link', { name: /POST \/checkout/ })
  expect(screen.getByText('1 failed')).toBeTruthy()
  await user.click(row)
  const spans = await screen.findByRole('list', { name: 'Spans' })
  expect(within(spans).getAllByRole('listitem')).toHaveLength(4)
  await user.click(within(spans).getByRole('button', { name: 'Hide 1 span below charge card' }))
  expect(within(spans).getAllByRole('listitem')).toHaveLength(3)
  await user.click(within(spans).getByRole('button', { name: /^charge card/ }))
  const panel = await screen.findByRole('dialog')
  expect(within(panel).getByText('The card was declined')).toBeTruthy()
  expect(within(panel).getByText('CardError')).toBeTruthy()
  expect(await within(panel).findByText(/Payment failed/)).toBeTruthy()
  expect(router.state.location.search).toEqual({ span: '0000000000000003' })
})

test('a trace that has expired says so', async () => {
  renderApp('/project/1/traces/00000000000000000000000000000001')
  expect(await screen.findByText('This trace is not here')).toBeTruthy()
})

test('changes the settings', async () => {
  const { user, world } = renderApp('/project/1/logs/settings')
  const days = await screen.findByLabelText('Keep logs for (days)')
  await user.clear(days)
  await user.type(days, '30')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(logs(world).settings).toMatchObject({ retention_days: 30, daily_limit_mb: null }))
})

test('a tree of spans keeps strange ones', () => {
  const span = (span_id: string, parent_span_id: string) =>
    ({ uuid: span_id, span_id, parent_span_id, timestamp: '2026-01-01T00:00:00Z', duration_nano: 1e6 }) as Span
  // One without its parent, one that is its own parent, and two in a circle.
  const spans = [span('a', '0'), span('b', 'a'), span('c', 'gone'), span('d', 'd'), span('e', 'f'), span('f', 'e'), span('g', 'b')]
  const { rows } = toTree(spans)
  expect(rows.map(({ span: { span_id }, depth, below }) => [span_id, depth, below])).toEqual([
    ['a', 0, 2],
    ['b', 1, 1],
    ['g', 2, 0],
    ['c', 0, 0],
    ['d', 0, 0],
    ['e', 0, 1],
    ['f', 1, 0],
  ])
  expect(visible(rows, new Set(['a'])).map((row) => row.span.span_id)).toEqual(['a', 'c', 'd', 'e', 'f'])
})

test('writes times', () => {
  expect([500, 1500, 2.5e6, 420e6, 1.25e9, 90e9].map(formatNanos)).toEqual(['500 ns', '1.50 µs', '2.50 ms', '420 ms', '1.25 s', '1 min 30 s'])
})

test('reads views of PostHog', () => {
  const filter = { key: 'n', type: 'log_attribute', operator: 'exact', value: 7 }
  const group = (type: string, values: unknown[]) => ({ type, values: [{ type, values }] })
  const view = { severityLevels: ['error', 'odd'], serviceNames: [], searchTerm: 'x', dateRange: { date_from: '-7d' } }
  expect(fromView({ ...view, filterGroup: group('AND', [filter, filter]) })).toMatchObject({
    from: '-7d',
    q: 'x',
    levels: ['error'],
    services: undefined,
    filters: [{ ...filter, value: ['7'] }, { ...filter, value: ['7'] }],
  })
  expect(fromView({ ...view, filterGroup: group('OR', [filter, filter]) })).toBeNull()
  const search = { from: '-1d', to: undefined, q: 'a', levels: ['warn' as const], services: ['shop'] }
  expect(fromView(toView(search))).toMatchObject(search)
})

test('makes an alert from the filters', async () => {
  const { user, router } = renderApp('/project/1/logs?levels=["error"]')
  await user.click(await screen.findByRole('button', { name: 'Alert' }))
  await user.type(await screen.findByLabelText('Name'), 'Many errors')
  await user.click(screen.getByRole('button', { name: 'Create alert' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/alerts'))
  expect((await screen.findAllByText('Many errors')).length).toBeGreaterThan(0)
})

test('shows attributes as columns, and groups by pattern', async () => {
  const { user, router } = renderApp('/project/1/logs?columns=["attributes.payment.provider"]')
  expect(await screen.findByRole('columnheader', { name: 'payment.provider' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Patterns' }))
  await user.click(await screen.findByRole('button', { name: 'Show logs like The cache is slow' }))
  await waitFor(() =>
    expect(router.state.location.search).toMatchObject({ filters: [{ key: 'message', operator: 'regex' }] }),
  )
  await table()
})

test('makes, stops and deletes a sampling rule', async () => {
  const { user, world } = renderApp('/project/1/logs/settings')
  await user.click(await screen.findByRole('button', { name: 'New rule' }))
  await user.type(await screen.findByLabelText('Name'), 'Health')
  await user.type(screen.getByLabelText('Attribute'), 'http.route')
  await user.type(screen.getByLabelText('Value'), '/health')
  await user.click(screen.getByRole('button', { name: 'Create rule' }))
  const list = await screen.findByRole('list', { name: 'Sampling rules' })
  expect(within(list).getByText('Leaves out matching logs')).toBeTruthy()
  await user.click(within(list).getByRole('switch', { name: 'Health' }))
  await waitFor(() => expect(logs(world).rules[0]?.enabled).toBe(false))
  await user.click(within(list).getByRole('button', { name: 'Delete Health' }))
  await user.click(await screen.findByRole('button', { name: 'Delete rule' }))
  expect(await screen.findByText('No rules: everything is stored.')).toBeTruthy()
})
