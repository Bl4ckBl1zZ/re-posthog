import { cleanup, screen, waitFor, within } from '@testing-library/react'
import { expect, test } from 'vitest'

import { dashboards } from '@/features/dashboards/mock'
import { LOSS_TEXT } from '@/features/insights/loss'
import { fail } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent } from '@/testing/world'

import { alerts } from './mock'

const ALERTS = '/api/projects/1/alerts/'
const SUBSCRIPTIONS = '/api/projects/1/subscriptions/'
const FIRST = '0195cccc-0000-7000-8000-000000000001'
const ROBIN = '0195aaaa-0000-7000-8000-000000000001'

type User = ReturnType<typeof renderApp>['user']
const next = (user: User) => user.click(screen.getByRole('button', { name: 'Continue' }))

test('makes an alert in four steps, with a chat', async () => {
  const { user, world } = renderApp('/project/1/alerts')
  await user.click(await screen.findByRole('button', { name: 'New alert' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'New alert' }))
  await user.type(dialog.getByLabelText('Name'), 'Views fell')
  await user.click(dialog.getByLabelText('Insight'))
  await user.click(await screen.findByRole('option', { name: 'Visits per day' }))
  await user.click(await dialog.findByLabelText('Fire when it'))
  await user.click(await screen.findByRole('option', { name: 'decreases by' }))
  await user.click(dialog.getByLabelText('Measured in'))
  await user.click(await screen.findByRole('option', { name: /^%/ }))
  // Nothing can go on without a limit, and the form says so.
  await next(user)
  expect(await dialog.findByText('Enter at least one threshold.')).toBeTruthy()
  await user.type(dialog.getByLabelText('More than (%)'), '20')
  expect(await dialog.findByText(/It would have fired in/)).toBeTruthy()
  await next(user)
  await user.click(await dialog.findByRole('switch', { name: 'Quiet hours' }))
  expect(dialog.getByLabelText<HTMLInputElement>('From').value).toBe('22:00')
  await next(user)
  await user.type(await dialog.findByLabelText('Webhook address'), 'hooks.slack.com')
  await user.click(dialog.getByRole('button', { name: 'Add' }))
  expect(await dialog.findByText(/must start with https/)).toBeTruthy()
  await user.clear(dialog.getByLabelText('Webhook address'))
  await user.type(dialog.getByLabelText('Webhook address'), 'https://hooks.slack.com/services/secret{Enter}')
  expect(await dialog.findByText('Added when saved')).toBeTruthy()
  await next(user)
  expect(await dialog.findByText('decrease above 20%')).toBeTruthy()
  expect(dialog.getByText('1 person + 1 destination')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Create alert' }))
  await waitFor(() => expect(sent(world, 'POST', ALERTS)).toHaveLength(1))
  expect(sent(world, 'POST', ALERTS)[0]).toMatchObject({
    name: 'Views fell',
    insight: 1,
    condition: { type: 'relative_decrease' },
    threshold: { configuration: { type: 'percentage', bounds: { lower: null, upper: 0.2 } } },
    config: { type: 'TrendsAlertConfig', series_index: 0 },
    schedule_restriction: { blocked_windows: [{ start: '22:00', end: '07:00' }] },
    subscribed_users: [ROBIN],
    destinations: [{ type: 'slack', webhook_url: 'https://hooks.slack.com/services/secret' }],
  })
  expect(await screen.findByRole('link', { name: 'Views fell' })).toBeTruthy()
})

test('simulates a detector on past data', async () => {
  const { user, world } = renderApp(`/project/1/alerts?alert=${FIRST}`)
  const dialog = within(await screen.findByRole('dialog', { name: 'Edit alert' }))
  await user.click(await dialog.findByRole('radio', { name: /Anomaly detection/ }))
  await user.click(await dialog.findByRole('button', { name: 'Simulate' }))
  expect(await dialog.findByText('1 anomaly')).toBeTruthy()
  expect(dialog.getByText('Flagged: 2026-12-21')).toBeTruthy()
  expect(sent(world, 'POST', `${ALERTS}simulate/`)[0]).toMatchObject({
    insight: 1,
    detector_config: { type: 'zscore', threshold: 0.95, window: 90, preprocessing: { diffs_n: 1 } },
    date_from: '-30d',
  })
})

test('changes only what was changed, and shows the history', async () => {
  const { user, world } = renderApp(`/project/1/alerts?alert_id=${FIRST}`, (prepared) => {
    for (const { insight } of alerts(prepared).items) insight.import_loss = []
  })
  const dialog = within(await screen.findByRole('dialog', { name: 'Edit alert' }))
  expect(await dialog.findByText(LOSS_TEXT)).toBeTruthy()
  await user.click(dialog.getByRole('tab', { name: 'History' }))
  expect(await dialog.findByText(/is less than lower threshold/)).toBeTruthy()
  expect(dialog.getByText('Email: robin@example.com')).toBeTruthy()
  await user.click(dialog.getByRole('tab', { name: 'Schedule' }))
  await user.click(await dialog.findByRole('switch', { name: 'Skip weekends' }))
  // A test would not be about what is on the screen.
  expect(dialog.getByRole<HTMLButtonElement>('button', { name: 'Test delivery' }).disabled).toBe(true)
  await user.click(dialog.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${ALERTS}${FIRST}/`)).toEqual([{ skip_weekend: true }]))
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull())
})

test('snoozes and wakes up', async () => {
  const { user, world } = renderApp(`/project/1/alerts?alert=${FIRST}`)
  await user.click(await screen.findByRole('button', { name: 'Snooze' }))
  await user.click(await screen.findByRole('menuitem', { name: '4 hours' }))
  await user.click(await screen.findByRole('button', { name: 'Clear snooze' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${ALERTS}${FIRST}/`)).toEqual([{ snoozed_until: '4h' }, { snoozed_until: null }]))
})

test('switches, tests and deletes in the list', async () => {
  const { user, world } = renderApp('/project/1/alerts')
  await user.click(await screen.findByRole('switch', { name: 'Disable Too few views' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${ALERTS}${FIRST}/`)).toEqual([{ enabled: false }]))
  await user.click(screen.getByRole('button', { name: 'More options for Too few views' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Test delivery' }))
  expect(await screen.findByText('A test is on its way')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'More options for Too few views' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete' }))
  await waitFor(() => expect(alerts(world).items).toHaveLength(1))
  await waitFor(() => expect(screen.queryByText('Too few views')).toBeNull())
})

test('searches and sorts on the server, and keeps it in the address', async () => {
  const { user, world, router } = renderApp('/project/1/alerts')
  await screen.findByText('Too few views')
  await user.type(screen.getByLabelText('Search for alerts'), 'sign')
  await waitFor(() => expect(screen.queryByText('Too few views')).toBeNull())
  await user.click(screen.getByRole('button', { name: 'Last checked' }))
  await waitFor(() => expect(router.state.location.search).toMatchObject({ search: 'sign', order: 'last_checked_at' }))
  await waitFor(() => expect(world.requests.at(-1)?.query).toContain('order=last_checked_at'))
  await user.type(screen.getByLabelText('Search for alerts'), 'xyz')
  expect(await screen.findByText('No alerts match your filters')).toBeTruthy()
})

test.each([
  ['alerts', 'Search for alerts', ALERTS],
  ['subscriptions', 'Search by name', SUBSCRIPTIONS],
])('the box of %s shows the text that the list remembers', async (page, label, path) => {
  const first = renderApp(`/project/1/${page}`)
  await first.user.type(await screen.findByLabelText(label), 'sign')
  await waitFor(() => expect(first.router.state.location.search).toMatchObject({ search: 'sign' }))
  cleanup()
  const { router, world } = renderApp(`/project/1/${page}`)
  await waitFor(() => expect(screen.getByLabelText<HTMLInputElement>(label).value).toBe('sign'))
  expect(router.state.location.search).toMatchObject({ search: 'sign' })
  await waitFor(() => expect(world.requests.some((one) => one.path === path && one.query.includes('search=sign'))).toBe(true))
})

test('says that an alert is gone, and that the list did not load', async () => {
  renderApp('/project/1/alerts?alert=0195cccc-0000-7000-8000-000000000999', (world) => {
    world.intercept = ({ path }) => (path === ALERTS ? fail(403, 'permission_denied', 'No access.') : undefined)
  })
  expect(await screen.findByRole('dialog', { name: 'Alert not found' })).toBeTruthy()
  expect(await screen.findByText('No access.')).toBeTruthy()
})

test('a channel of an alert that was moved gets its address', async () => {
  const { user, world } = renderApp(`/project/1/alerts?alert=${FIRST}`, (created) => {
    alerts(created).destinations.set(FIRST, [{ id: 'old', type: 'slack', webhook_url: '#general', needs_address: true }])
  })
  await user.click(await screen.findByRole('tab', { name: 'Notify' }))
  await user.type(await screen.findByLabelText('Webhook address for #general'), 'https://hooks.example.com/a')
  await user.click(screen.getByRole('button', { name: 'Save address' }))
  await waitFor(() => expect(screen.queryByLabelText('Webhook address for #general')).toBeNull())
  expect(sent(world, 'POST', `${ALERTS}${FIRST}/destinations/`)[0]).toMatchObject({ type: 'slack', replaces: 'old' })
  expect(await screen.findByText('https://hooks.example.com')).toBeTruthy()
})

test('makes a subscription in four steps and lands on its page', async () => {
  const { user, world, router } = renderApp('/project/1/subscriptions/new')
  const dialog = within(await screen.findByRole('dialog', { name: 'New subscription' }))
  await user.click(dialog.getByRole('button', { name: 'A dashboard' }))
  await user.click(dialog.getByLabelText('Dashboard'))
  const [dashboard] = dashboards(world).items
  await user.click(await screen.findByRole('option', { name: dashboard?.name ?? '' }))
  expect(dialog.getByLabelText<HTMLInputElement>('Name').value).toBe(dashboard?.name)
  await user.click(await dialog.findByLabelText('Insights to include'))
  await user.click(await screen.findByRole('option', { name: 'Orders this week' }))
  await user.keyboard('{Escape}')
  await next(user)
  await user.type(await dialog.findByLabelText('Recipients'), 'ada@example.com')
  await user.click(await screen.findByRole('option', { name: /ada@example.com/ }))
  await user.keyboard('{Escape}')
  await user.type(dialog.getByLabelText('Message'), 'Our week')
  await next(user)
  await user.click(await dialog.findByRole('button', { name: 'Friday' }))
  expect(dialog.getByText(/Next planned delivery/)).toBeTruthy()
  await next(user)
  expect(await dialog.findByText('Every week on Monday and Friday at 09:00')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Create subscription' }))
  await waitFor(() => expect(sent(world, 'POST', SUBSCRIPTIONS)).toHaveLength(1))
  expect(sent(world, 'POST', SUBSCRIPTIONS)[0]).toMatchObject({
    dashboard: dashboard?.id,
    dashboard_export_insights: [12],
    target_type: 'email',
    target_value: 'robin@example.com,ada@example.com',
    message: 'Our week',
    frequency: 'weekly',
    byweekday: ['monday', 'friday'],
    send_test_now: true,
  })
  expect(await screen.findByText(/the server refused the message/)).toBeTruthy()
  expect(router.state.location.pathname).toMatch(/\/subscriptions\/\d+$/)
  await user.click(screen.getByRole('button', { name: 'Test delivery' }))
  expect(await screen.findByText('Manual')).toBeTruthy()
})

test('subscriptions are switched, filtered, deleted and brought back in the list', async () => {
  const { user, world } = renderApp('/project/1/subscriptions')
  await user.click(await screen.findByRole('switch', { name: 'Disable Monday numbers' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${SUBSCRIPTIONS}5/`)[0]).toEqual({ enabled: false, send_test_now: false }))
  await user.click(screen.getByRole('tab', { name: 'Insight' }))
  expect(await screen.findByText('No subscriptions yet')).toBeTruthy()
  await user.click(screen.getByRole('tab', { name: 'Dashboard' }))
  await user.click(await screen.findByRole('button', { name: 'Actions of Monday numbers' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }))
  await user.click(await screen.findByRole('button', { name: 'Undo' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${SUBSCRIPTIONS}5/`).at(-1)).toEqual({ deleted: false, send_test_now: false }))
  expect(await screen.findByRole('link', { name: 'Monday numbers' })).toBeTruthy()
})

test('old links to subscriptions still lead there', async () => {
  const { router } = renderApp('/project/1/alerts?tab=subscriptions&subscription=5')
  expect(await screen.findByRole('heading', { name: 'Monday numbers' })).toBeTruthy()
  expect(router.state.location.pathname).toBe('/project/1/subscriptions/5')
})

test('a report that went to a channel at PostHog asks for the address and starts', async () => {
  const { user, world } = renderApp('/project/1/subscriptions/5', (created) => {
    Object.assign(alerts(created).subscriptions[0] ?? {}, {
      target_type: 'slack',
      target_value: '#general',
      enabled: false,
      needs_address: true,
      moved_note: 'It went to #general in Slack.',
    })
  })
  await user.type(await screen.findByLabelText('Webhook address for #general'), 'https://hooks.example.com/a')
  await user.click(screen.getByRole('button', { name: 'Save and switch on' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${SUBSCRIPTIONS}5/`)).toHaveLength(1))
  expect(sent(world, 'PATCH', `${SUBSCRIPTIONS}5/`)[0]).toMatchObject({ target_value: 'https://hooks.example.com/a', enabled: true })
  await waitFor(() => expect(screen.queryByText(/It went to #general/)).toBeNull())
})

test('an alert on logs opens in the form of logs', async () => {
  const { router } = renderApp('/project/1/alerts', (created) => {
    const [first] = alerts(created).items
    if (first) first.config = { type: 'HogQLAlertConfig', logs: { filter: {}, trigger: {} } }
  })
  const list = await screen.findByRole('table', { name: 'Alerts' })
  const link = await within(list).findByRole('link', { name: /^Too few views/ })
  const path = link.getAttribute('href') ?? ''
  expect(path).toMatch(/^\/project\/1\/logs\/alerts\/0195cccc-/)
  // Mails that were sent before lead to the list.
  await router.navigate({ to: '/project/$teamId/alerts', params: { teamId: 1 }, search: { alert: path.split('/').at(-1) } })
  await waitFor(() => expect(router.state.location.pathname).toBe(path))
})

test('an insight shows its alerts over the page', async () => {
  const { user, router } = renderApp('/project/1/insights')
  await user.click(await screen.findByRole('link', { name: /Visits per day/ }))
  await user.click(await screen.findByRole('button', { name: /^Alerts and subscriptions/ }))
  await user.click(await screen.findByRole('menuitem', { name: 'Alerts (2)' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'Manage alerts' }))
  expect(await dialog.findByText('2 alerts')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Open Too few views' }))
  expect(await screen.findByRole('dialog', { name: 'Edit alert' })).toBeTruthy()
  expect(router.state.location.pathname).toContain('/insights/')
})

test('a dashboard has subscriptions and no alerts', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: 'Alerts and subscriptions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Subscriptions' }))
  expect(screen.queryByRole('menuitem', { name: /^Alerts/ })).toBeNull()
  await user.click(await screen.findByRole('button', { name: 'Create subscription' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'New subscription' }))
  expect(await dialog.findByLabelText('Insights to include')).toBeTruthy()
  for (let step = 0; step < 3; step++) await next(user)
  await user.click(await dialog.findByRole('button', { name: 'Create subscription' }))
  await waitFor(() => expect(sent(world, 'POST', SUBSCRIPTIONS)).toHaveLength(1))
  expect(sent(world, 'POST', SUBSCRIPTIONS)[0]).toMatchObject({ dashboard: 1 })
  expect(sent(world, 'POST', SUBSCRIPTIONS)[0]).not.toHaveProperty('insight')
})
