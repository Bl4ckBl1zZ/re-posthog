import { screen, waitFor, within } from '@testing-library/react'
import { beforeEach, expect, test, vi } from 'vitest'

import { renderApp } from '@/testing/render'

import type { SamplingRule } from './api'
import { logs, makeLog, TRACE_ID } from './mock'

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
  // Rows are measured. With no height, all of them would be in the same place.
  vi.spyOn(owner(element, 'offsetHeight'), 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return this.dataset.index === undefined ? 2000 : 32
  })
  // It would say that everything has the size 0.
  vi.spyOn(ResizeObserver.prototype, 'observe').mockImplementation(() => undefined)
  return () => vi.restoreAllMocks()
})

const table = () => screen.findByRole('table', { name: 'Logs' })
const details = () => screen.findByRole('dialog', { name: 'Log details' })

test('searches and keeps the filters in the address', async () => {
  const { user, router, world } = renderApp('/project/1/logs?levels=["error","warn"]')
  expect(await within(await table()).findByText('The cache is slow')).toBeTruthy()
  expect(screen.queryByText('GET /products/5 200')).toBeNull()
  await user.type(screen.getByLabelText('Search logs'), 'payment')
  await waitFor(() => expect(router.state.location.search).toMatchObject({ q: 'payment', levels: ['error', 'warn'] }))
  await waitFor(() => expect(screen.queryByText('The cache is slow')).toBeNull())
  const last = world.requests.findLast(({ path }) => path.endsWith('/logs/query/'))
  expect(last?.body.query).toMatchObject({
    searchTerm: 'payment',
    severityLevels: ['error', 'warn'],
    dateRange: { date_from: '-1h', date_to: null },
    limit: 250,
  })
})

test('a click on the row opens the log, and its attributes become filters and columns', async () => {
  const { user, router } = renderApp('/project/1/logs')
  await user.click(await within(await table()).findByText(/Payment failed/))
  const panel = await details()
  expect(router.state.location.search).toMatchObject({ open: makeLog(0).uuid })
  await user.click(within(panel).getByRole('button', { name: 'Add payment.provider as column' }))
  expect(await within(await table()).findByRole('columnheader', { name: /payment.provider/ })).toBeTruthy()
  await user.click(within(panel).getByRole('button', { name: 'Show breakdown of payment.provider' }))
  expect(await within(panel).findByRole('list', { name: 'Values of payment.provider' })).toBeTruthy()
  await user.click(within(panel).getByRole('button', { name: 'Add payment.provider as filter' }))
  await waitFor(() =>
    expect(router.state.location.search).toMatchObject({
      filters: [{ key: 'payment.provider', type: 'log_attribute', operator: 'exact', value: ['stripe'] }],
    }),
  )
  await waitFor(() => expect(screen.queryByText('The cache is slow')).toBeNull())
  await user.click(screen.getByRole('button', { name: 'Remove filter payment.provider is stripe' }))
  expect(await screen.findByText('The cache is slow')).toBeTruthy()
})

test('shows the raw log and the errors of its session', async () => {
  const { user } = renderApp('/project/1/logs?levels=["error"]')
  await user.click(await within(await table()).findByText(/Payment failed/))
  const panel = await details()
  await user.click(await within(panel).findByRole('tab', { name: 'Related errors (1)' }))
  expect(await within(panel).findByText('CardError')).toBeTruthy()
  await user.click(within(panel).getByRole('tab', { name: 'Raw' }))
  // Parsed, the message is an object and no text with escapes.
  expect(within(panel).getByRole('region', { name: 'Raw log' }).textContent).toContain('"message": "Payment failed"')
})

test('a link opens a log that the list does not show', async () => {
  const old = makeLog(500, { body: 'from last week', timestamp: new Date(Date.now() - 6 * 86_400_000).toISOString() })
  renderApp(`/project/1/logs?q=nothing&open=${old.uuid}&at=${encodeURIComponent(old.timestamp)}`, (world) => logs(world).logs.push(old))
  expect((await within(await details()).findAllByText('from last week')).length).toBeGreaterThan(0)
})

test('moves with keys, selects and pins', async () => {
  const { user, router } = renderApp('/project/1/logs')
  await within(await table()).findByText('The cache is slow')
  // Leaves the search, which has the focus at first.
  await user.keyboard('{Enter}jj ')
  const box = within(await table()).getAllByRole('checkbox')
  await waitFor(() => expect(box.filter((one) => one.getAttribute('aria-checked') === 'true')).toHaveLength(1))
  await user.keyboard('{Enter}')
  expect(await details()).toBeTruthy()
  const { open } = router.state.location.search as { open?: string }
  await user.keyboard('j')
  await waitFor(() => expect((router.state.location.search as { open?: string }).open).not.toBe(open))
  await user.keyboard('{Escape}')
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Log details' })).toBeNull())
  await user.hover(within(await table()).getByText('The cache is slow'))
  const pins = await within(await table()).findAllByRole('button', { name: 'Pin log' })
  expect(pins).toHaveLength(2)
  // Here the pointer leaves the row on its way to a button in it, but the row of the cursor keeps its buttons.
  await user.click(pins[1]!)
  expect(await screen.findByRole('table', { name: 'Pinned logs' })).toBeTruthy()
})

test('facets include and leave out values', async () => {
  const { user, router } = renderApp('/project/1/logs')
  await table()
  const value = await screen.findByRole('button', { name: /payments/ })
  await user.click(value)
  await waitFor(() => expect(router.state.location.search).toMatchObject({ services: ['payments'] }))
  await user.click(screen.getByRole('button', { name: 'Hide filters' }))
  expect(screen.queryByLabelText('Search facets')).toBeNull()
})

test('follows new logs above what is loaded, each once', async () => {
  const { user, world } = renderApp('/project/1/logs')
  expect(await within(await table()).findByText('The cache is slow')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Live tail' }))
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

test('without results it offers a longer time', async () => {
  const { user, router } = renderApp('/project/1/logs?q=nothing-like-this')
  expect(await screen.findByText('No logs found')).toBeTruthy()
  expect(screen.getByRole('link', { name: 'Check drop rules' })).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Expand time range' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ from: '-2h' }))
})

test('saves a view, opens it by its link, and asks before it goes', async () => {
  const { user, router, world } = renderApp('/project/1/logs?levels=["error"]')
  await user.click(await screen.findByRole('button', { name: 'Saved views' }))
  await user.click(await screen.findByRole('button', { name: 'Save current view' }))
  await user.type(await screen.findByLabelText('Name'), 'Errors')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  expect(await screen.findByRole('heading', { name: 'Errors' })).toBeTruthy()
  await router.navigate({ to: '/project/$teamId/logs', params: { teamId: 1 }, search: { saved: 'view1' } })
  await waitFor(() => expect(router.state.location.search).toMatchObject({ levels: ['error'], saved: 'view1' }))
  await user.click(screen.getByRole('button', { name: 'Saved views' }))
  await user.click(await screen.findByRole('button', { name: 'More for Errors' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  expect(logs(world).views).toHaveLength(1)
  await user.click(await screen.findByRole('button', { name: 'Delete view' }))
  await waitFor(() => expect(logs(world).views).toHaveLength(0))
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  await waitFor(() => expect(logs(world).views).toHaveLength(1))
})

test('an old address keeps its filters, or says what it lost', async () => {
  const group = (type: string) => ({
    type,
    values: ['a', 'b'].map((value) => ({ key: 'k', type: 'log_attribute', operator: 'exact', value })),
  })
  const address = (type: string) =>
    `/project/1/logs?searchTerm=slow&dateRange=${encodeURIComponent('{"date_from":"-7d"}')}&filterGroup=${encodeURIComponent(JSON.stringify(group(type)))}`
  const { router } = renderApp(address('AND'))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ q: 'slow', from: '-7d', filters: [{ key: 'k', value: ['a'] }, { key: 'k', value: ['b'] }] }))
  await router.navigate({ href: address('OR') })
  expect(await screen.findByText(/one of several is enough/)).toBeTruthy()
})

test('groups by an attribute and opens a group', async () => {
  const groups = encodeURIComponent('[{"type":"log","key":"service_name"}]')
  const { user, router } = renderApp(`/project/1/logs?show=group&groups=${groups}`)
  await user.click(await screen.findByRole('button', { name: 'Show the logs of payments' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ filters: [{ key: 'service_name', type: 'log', value: ['payments'] }] }))
  expect(await within(await table()).findByText(/Payment failed/)).toBeTruthy()
})

test('shows patterns, and compares them with another time', async () => {
  const { user, router } = renderApp('/project/1/logs?show=patterns')
  const patterns = await screen.findByRole('table', { name: 'Patterns' })
  expect(await within(patterns).findByText('The cache is slow')).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Compare' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ compare: 'previous' }))
  expect((await screen.findAllByText('New')).length).toBeGreaterThan(0)
})

test('columns are chosen, moved and remembered', async () => {
  const { user } = renderApp('/project/1/logs')
  await table()
  await user.click(screen.getByRole('button', { name: 'Configure columns' }))
  const dialog = await screen.findByRole('dialog', { name: 'Configure columns' })
  await user.click(within(within(dialog).getByRole('list', { name: 'Available columns' })).getByRole('button', { name: /^Service/ }))
  await user.click(within(dialog).getByRole('button', { name: 'Move Service up' }))
  await user.click(within(dialog).getByRole('button', { name: 'Save' }))
  const headers = await within(await table()).findAllByRole('columnheader')
  expect(headers.map(({ textContent }) => textContent).slice(1, 3)).toEqual(['Service', 'Timestamp'])
  expect(localStorage.getItem('logs-1-columns')).toContain('service')
})

test('makes an alert in four steps', async () => {
  const { user, router, world } = renderApp('/project/1/logs/alerts')
  await user.click(await screen.findByRole('button', { name: 'New alert' }))
  await user.type(await screen.findByLabelText('Name'), 'Many errors')
  await user.click(screen.getByRole('button', { name: 'Next' }))
  expect(await screen.findByText('Resolutions')).toBeTruthy()
  await user.click(screen.getByRole('switch', { name: 'Advanced' }))
  const end = await screen.findByRole('switch', { name: 'Tell me when it is over' })
  expect(end.getAttribute('aria-checked')).toBe('true')
  await user.click(end)
  await user.click(screen.getByRole('button', { name: 'Next' }))
  await user.click(screen.getByRole('button', { name: 'Next' }))
  expect(within(screen.getByLabelText('Review')).getByText('More than 100 logs in 5 minutes')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Create alert' }))
  await waitFor(() => {
    const made = world.requests.find(({ method, path }) => method === 'POST' && path.endsWith('/alerts/'))
    expect(made?.body.config).toMatchObject({ notify_on_end: false })
  })
  await waitFor(() => expect(router.state.location.pathname).toMatch(/^\/project\/1\/logs\/alerts\/0195/))
  expect(await screen.findByRole('heading', { name: 'Many errors' })).toBeTruthy()
  await router.navigate({ to: '/project/$teamId/logs/alerts', params: { teamId: 1 } })
  expect(await within(await screen.findByRole('table', { name: 'Alerts on logs' })).findByText('Many errors')).toBeTruthy()
})

test('an alert from the viewer takes its filters', async () => {
  const { user } = renderApp('/project/1/logs?services=["payments"]&levels=["warn"]')
  // No log fits, and that is no reason against an alert.
  expect(await screen.findByText('No logs found')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'New alert with these filters' }))
  const dialog = await screen.findByRole('dialog', { name: 'New alert' })
  expect(within(dialog).getByText('payments')).toBeTruthy()
  expect(within(dialog).getByText('warn')).toBeTruthy()
})

test('makes, moves, stops and deletes a drop rule', async () => {
  const first: SamplingRule = {
    id: 'old',
    name: 'Slow down',
    enabled: true,
    rule_type: 'rate_limit',
    scope_service: null,
    config: { logs_per_second: 5 },
    source: 'logs',
    scope_path_pattern: null,
    dropped_24h: 1200,
  }
  const { user, world, router } = renderApp('/project/1/logs/settings', (state) => logs(state).rules.push(first))
  expect(await screen.findByText('1,200 dropped')).toBeTruthy()
  await user.click(screen.getByRole('link', { name: 'New drop rule' }))
  await user.type(await screen.findByLabelText('Name'), 'Warnings')
  await user.click(screen.getByRole('radio', { name: 'Rate limit' }))
  await user.click(screen.getByRole('button', { name: 'Create rule' }))
  const rules = await screen.findByRole('table', { name: 'Drop rules' })
  await within(rules).findByText('Warnings')
  within(rules).getByRole('button', { name: /^Move Warnings/ }).focus()
  await user.keyboard('{ArrowUp}')
  await waitFor(() => expect(logs(world).rules.map(({ name }) => name)).toEqual(['Warnings', 'Slow down']))
  await user.click(within(rules).getByRole('switch', { name: 'Slow down is on' }))
  await waitFor(() => expect(logs(world).rules.find(({ id }) => id === 'old')?.enabled).toBe(false))
  await user.click(within(rules).getByRole('link', { name: 'Warnings' }))
  await user.click(await screen.findByRole('button', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Delete rule' }))
  await waitFor(() => expect(router.state.location.pathname).toBe('/project/1/logs/settings'))
  await waitFor(() => expect(logs(world).rules.map(({ name }) => name)).toEqual(['Slow down']))
})

test('changes the settings', async () => {
  const { user, world } = renderApp('/project/1/logs/settings')
  const days = await screen.findByLabelText('Keep logs for (days)')
  await user.clear(days)
  await user.type(days, '30')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(logs(world).settings).toMatchObject({ retention_days: 30, daily_limit_mb: null }))
})

test('lists single spans, and shows a trace over them', async () => {
  const { user, router } = renderApp('/project/1/traces')
  const spans = await screen.findByRole('table', { name: 'Spans' })
  expect(await within(spans).findByText('POST api.stripe.com')).toBeTruthy()
  await user.click(within(spans).getByText('charge card'))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ trace: TRACE_ID, span: '0000000000000003' }))
  const drawer = await screen.findByRole('dialog')
  const rows = await within(drawer).findByRole('list', { name: 'Spans' })
  expect(within(rows).getAllByRole('listitem')).toHaveLength(4)
  expect(within(drawer).getByText('The card was declined')).toBeTruthy()
  expect(within(drawer).getByText('CardError')).toBeTruthy()
  await user.click(within(rows).getByRole('button', { name: 'Hide 1 span below charge card' }))
  expect(within(rows).getAllByRole('listitem')).toHaveLength(3)
  await user.click(within(drawer).getByRole('tab', { name: 'Logs' }))
  expect(await within(drawer).findByText(/Payment failed/)).toBeTruthy()
  await user.click(within(drawer).getByRole('button', { name: 'Flame graph' }))
  expect(await within(drawer).findByRole('list', { name: 'Calls' })).toBeTruthy()
  await user.click(within(drawer).getByRole('button', { name: 'Close' }))
  await waitFor(() => expect(router.state.location.search).not.toHaveProperty('trace'))
  expect(screen.getByRole('table', { name: 'Spans' })).toBeTruthy()
})

test('steps through the spans of a trace with keys', async () => {
  const { user, router } = renderApp(`/project/1/traces/${TRACE_ID}`)
  await screen.findByRole('list', { name: 'Spans' })
  for (const span of ['0000000000000002', '0000000000000003']) {
    await user.keyboard('j')
    await waitFor(() => expect(router.state.location.search).toMatchObject({ span }))
  }
  await user.keyboard('{ArrowLeft}')
  await waitFor(() => expect(within(screen.getByRole('list', { name: 'Spans' })).getAllByRole('listitem')).toHaveLength(3))
})

test('sorts spans by both sides of a header', async () => {
  const { user, router } = renderApp('/project/1/traces')
  const spans = await screen.findByRole('table', { name: 'Spans' })
  const header = within(spans).getByRole('button', { name: 'Duration' })
  await user.click(header)
  await waitFor(() => expect(router.state.location.search).toMatchObject({ order: 'duration' }))
  await user.click(within(await screen.findByRole('table', { name: 'Spans' })).getByRole('button', { name: 'Duration' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ order: 'duration', ascending: true }))
})

test('an old link to a trace opens it', async () => {
  const { router } = renderApp(`/project/1/tracing?trace=${TRACE_ID}&span=0000000000000002`)
  expect(await screen.findByRole('dialog')).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/traces')
  expect(router.state.location.search).toMatchObject({ trace: TRACE_ID, span: '0000000000000002' })
})

test('a trace that has expired says so', async () => {
  renderApp('/project/1/traces/00000000000000000000000000000001')
  expect(await screen.findByText('This trace is not here')).toBeTruthy()
})

test('compares operations and opens one', async () => {
  const { user, router } = renderApp('/project/1/traces?show=operations')
  const operations = await screen.findByRole('table', { name: 'Operations' })
  expect(await within(operations).findByText('charge card')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Compare' }))
  await user.click(await screen.findByRole('menuitemradio', { name: 'Preceding period' }))
  expect(await screen.findByRole('button', { name: 'Regressed (4)' })).toBeTruthy()
  // The row opens the calls of both times, and the name the operation.
  await user.click(within(await screen.findByRole('table', { name: 'Operations compared' })).getAllByText('payments')[0]!)
  const dialog = within(await screen.findByRole('dialog', { name: /^Call tree diff: / }))
  const calls = within(await dialog.findByRole('list', { name: 'Calls, current' }))
  expect(await dialog.findByText('No spans at this time')).toBeTruthy()
  await user.click(calls.getAllByRole('button')[0]!)
  await user.click(await dialog.findByRole('button', { name: /^Zoom out of/ }))
  await user.click(dialog.getByRole('button', { name: 'Close' }))
  await user.click(await screen.findByRole('link', { name: 'charge card' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ service: 'payments', name: 'charge card' }))
  expect(await screen.findByText('1 of 1')).toBeTruthy()
  expect(await screen.findByRole('list', { name: 'Spans' })).toBeTruthy()
})

test('the address of a new alert leads to the list, where it is made', async () => {
  const { router } = renderApp('/project/1/logs/alerts/new')
  expect(await screen.findAllByRole('button', { name: 'New alert' })).not.toHaveLength(0)
  expect(router.state.location.pathname).toBe('/project/1/logs/alerts')
})
