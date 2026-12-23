import { fireEvent, screen, waitFor, within } from '@testing-library/react'
import { describe, expect, test } from 'vitest'

import { dashboards } from '@/features/dashboards/mock'
import { LOSS_TEXT } from '@/features/insights/loss'
import { fail, page } from '@/testing/mock'
import { renderApp } from '@/testing/render'
import { sent, type World } from '@/testing/world'

import { alerts } from './mock'
import { difference, kindOf, toInput, toValues } from './values'

const ALERTS = '/api/projects/1/alerts/'
const SUBSCRIPTIONS = '/api/projects/1/subscriptions/'
const FIRST = '0195cccc-0000-7000-8000-000000000001'

/** The lists to choose from belong to other features. */
const withInsight = (world: World) => {
  const query = { kind: 'InsightVizNode', source: { kind: 'TrendsQuery' } }
  world.intercept = ({ path }) =>
    path === '/api/projects/1/insights/'
      ? Response.json(page([{ id: 11, short_id: 'views001', name: 'Page views', query }]))
      : undefined
}

test('makes an alert on a change in percent', async () => {
  const { user, world } = renderApp('/project/1/alerts', withInsight)
  await user.click(await screen.findByRole('button', { name: 'New alert' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.type(dialog.getByLabelText('Name'), 'Views fell')
  await user.click(dialog.getByLabelText('Insight'))
  await user.click(await screen.findByRole('option', { name: 'Page views' }))
  await user.click(dialog.getByLabelText('Fires when'))
  await user.click(await screen.findByRole('option', { name: 'It fell by more than' }))
  await user.type(dialog.getByLabelText('More than'), '20')
  await user.click(dialog.getByRole('button', { name: 'Create alert' }))
  await waitFor(() => expect(sent(world, 'POST', ALERTS)).toHaveLength(1))
  expect(sent(world, 'POST', ALERTS)[0]).toMatchObject({
    name: 'Views fell',
    insight: 11,
    condition: { type: 'relative_decrease' },
    threshold: { configuration: { type: 'percentage', bounds: { lower: null, upper: 0.2 } } },
    config: { type: 'TrendsAlertConfig', series_index: 0 },
    subscribed_users: ['0195aaaa-0000-7000-8000-000000000001'],
  })
  // It is open next to the list.
  expect(await screen.findByText(/Not checked yet/)).toBeTruthy()
})

test('says at the field what is missing', async () => {
  const { user } = renderApp('/project/1/alerts', withInsight)
  await user.click(await screen.findByRole('button', { name: 'New alert' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.type(dialog.getByLabelText('Name'), 'No limits')
  await user.click(dialog.getByLabelText('Insight'))
  await user.click(await screen.findByRole('option', { name: 'Page views' }))
  await user.click(dialog.getByRole('button', { name: 'Create alert' }))
  expect(await dialog.findByText('Set a lower or an upper limit.')).toBeTruthy()
})

test('shows the history, snoozes and wakes up', async () => {
  const { user, world } = renderApp(`/project/1/alerts?alert=${FIRST}`, (prepared) => {
    for (const { insight } of alerts(prepared).items) insight.import_loss = []
  })
  const panel = within(await screen.findByRole('dialog', { name: 'Too few views' }))
  expect(await panel.findByText(/is less than lower threshold/)).toBeTruthy()
  expect(panel.getByText('Email: robin@example.com')).toBeTruthy()
  expect(panel.getByText(LOSS_TEXT)).toBeTruthy()
  await user.click(panel.getByRole('button', { name: 'Snooze' }))
  await user.click(await screen.findByRole('menuitem', { name: 'For 4 hours' }))
  await user.click(await panel.findByRole('button', { name: 'Wake up' }))
  await waitFor(() => expect(sent(world, 'PATCH', `${ALERTS}${FIRST}/`)).toHaveLength(2))
  expect(sent(world, 'PATCH', `${ALERTS}${FIRST}/`)).toEqual([{ snoozed_until: '4h' }, { snoozed_until: null }])
})

test('adds a chat and hides its address', async () => {
  const { user } = renderApp(`/project/1/alerts?alert=${FIRST}`)
  await user.type(await screen.findByLabelText('Webhook address'), 'https://hooks.slack.com/services/secret')
  await user.click(screen.getByRole('button', { name: 'Add' }))
  expect(await screen.findByText('https://hooks.slack.com')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: /^Remove Slack/ }))
  await waitFor(() => expect(screen.queryByText('https://hooks.slack.com')).toBeNull())
})

test('deletes an alert after asking', async () => {
  const { user, world } = renderApp(`/project/1/alerts?alert=${FIRST}`)
  await user.click(await screen.findByRole('button', { name: 'Delete alert' }))
  await user.click(within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Delete alert' }))
  await waitFor(() => expect(alerts(world).items).toHaveLength(1))
  await waitFor(() => expect(screen.queryByText('Too few views')).toBeNull())
})

test('makes a subscription and sends one by hand', async () => {
  const { user, world } = renderApp('/project/1/alerts?tab=subscriptions', withInsight)
  await user.click(await screen.findByRole('button', { name: 'New subscription' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.click(dialog.getByLabelText('Insight'))
  await user.click(await screen.findByRole('option', { name: 'Page views' }))
  await user.click(dialog.getByRole('button', { name: 'Create subscription' }))
  await waitFor(() => expect(sent(world, 'POST', SUBSCRIPTIONS)).toHaveLength(1))
  expect(sent(world, 'POST', SUBSCRIPTIONS)[0]).toMatchObject({
    insight: 11,
    target_type: 'email',
    target_value: 'robin@example.com',
    frequency: 'weekly',
    send_test_now: true,
  })
  expect(await screen.findByText(/the server refused the message/)).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Send one now' }))
  expect(await screen.findByText('On its way')).toBeTruthy()
})

test('sends chosen insights of a dashboard, at a time of the project', async () => {
  const { user, world } = renderApp('/project/1/alerts?tab=subscriptions')
  await user.click(await screen.findByRole('button', { name: 'New subscription' }))
  const dialog = within(await screen.findByRole('dialog'))
  await user.click(dialog.getByLabelText('Send'))
  await user.click(await screen.findByRole('option', { name: 'A dashboard' }))
  await user.click(dialog.getByLabelText('Dashboard'))
  const [dashboard] = dashboards(world).items
  await user.click(await screen.findByRole('option', { name: dashboard?.name ?? '' }))
  await user.click(await dialog.findByLabelText('Its insights'))
  await user.click(await screen.findByRole('option', { name: 'Orders this week' }))
  await user.keyboard('{Escape}')
  // 9 o'clock in Berlin, in summer.
  fireEvent.change(dialog.getByLabelText('First time'), { target: { value: '2026-07-01T09:00' } })
  await user.click(dialog.getByRole('button', { name: 'Create subscription' }))
  await waitFor(() => expect(sent(world, 'POST', SUBSCRIPTIONS)).toHaveLength(1))
  expect(sent(world, 'POST', SUBSCRIPTIONS)[0]).toMatchObject({
    dashboard: dashboard?.id,
    dashboard_export_insights: [12],
    start_date: '2026-07-01T07:00:00.000Z',
  })
})

test('shows that the list did not load', async () => {
  renderApp('/project/1/alerts', (world) => {
    world.intercept = ({ path }) => (path === ALERTS ? fail(403, 'permission_denied', 'No access.') : undefined)
  })
  expect(await screen.findByText('No access.')).toBeTruthy()
})

describe('values of the form', () => {
  test('come back as they were, with settings that the form does not know', () => {
    const { world } = renderApp('/project/1/alerts')
    const [alert] = alerts(world).items
    if (!alert) throw new Error('no alert')
    const other = {
      ...alert,
      config: { type: 'HogQLAlertConfig', column: 'n', evaluation: 'any_row', label_column: 'day' },
      detector_config: { type: 'mad' as const, threshold: 0.9, window: 40, preprocessing: { diffs_n: 1 } },
      threshold: null,
      schedule_restriction: { blocked_windows: [{ start: '22:00', end: '06:00' }, { start: '12:00', end: '13:00' }] },
    }
    const input = toInput(toValues(other, 'me'), 'HogQLQuery', other)
    expect(input).toMatchObject({
      config: other.config,
      detector_config: other.detector_config,
      schedule_restriction: other.schedule_restriction,
    })
    expect(difference(input, { ...input, name: 'before' })).toEqual({ name: other.name })
    const once = { ...other, config: { ...other.config, once: true, cooldown_minutes: 30 } }
    expect(toInput(toValues(once, 'me'), 'HogQLQuery', once).config).toEqual(once.config)
    expect(toInput({ ...toValues(once, 'me'), once: false }, 'HogQLQuery', once).config).toMatchObject({ once: false })
  })

  test('percent is a part of one on the server', () => {
    const values = { ...toValues(null, 'me'), rule: 'relative_increase' as const, upper: '7' }
    expect(toInput(values, null, null).threshold?.configuration.bounds?.upper).toBe(0.07)
  })

  test('the kind of an insight is inside of its nodes', () => {
    expect(kindOf({ kind: 'InsightVizNode', source: { kind: 'FunnelsQuery' } })).toBe('FunnelsQuery')
    expect(kindOf({ kind: 'PathsQuery' })).toBeNull()
  })
})

test('a report that went to a channel at PostHog asks for the address and starts', async () => {
  const { user, world } = renderApp('/project/1/alerts?tab=subscriptions&subscription=5', (created) => {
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
  expect(sent(world, 'PATCH', `${SUBSCRIPTIONS}5/`)[0]).toMatchObject({
    target_value: 'https://hooks.example.com/a',
    enabled: true,
  })
  await waitFor(() => expect(screen.queryByText(/It went to #general/)).toBeNull())
})

test('a channel of an alert that was moved gets its address', async () => {
  const { user, world } = renderApp(`/project/1/alerts?alert=${FIRST}`, (created) => {
    alerts(created).destinations.set(FIRST, [
      { id: 'old', type: 'slack', webhook_url: '#general', needs_address: true },
    ])
  })
  await user.type(await screen.findByLabelText('Webhook address for #general'), 'https://hooks.example.com/a')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(screen.queryByLabelText('Webhook address for #general')).toBeNull())
  expect(sent(world, 'POST', `${ALERTS}${FIRST}/destinations/`)[0]).toMatchObject({ type: 'slack', replaces: 'old' })
  expect(await screen.findByText('https://hooks.example.com')).toBeTruthy()
})

test('an insight makes an alert for itself', async () => {
  const { user, world, router } = renderApp('/project/1/insights')
  await user.click(await screen.findByRole('link', { name: /Visits per day/ }))
  await user.click(await screen.findByRole('button', { name: 'Alerts and subscriptions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'New alert' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'New alert' }))
  expect(dialog.getByLabelText('Insight').textContent).toBe('Visits per day')
  await user.type(dialog.getByLabelText('Name'), 'Few visits')
  await user.type(dialog.getByLabelText('Below'), '10')
  await user.click(dialog.getByRole('button', { name: 'Create alert' }))
  await waitFor(() => expect(sent(world, 'POST', ALERTS)).toHaveLength(1))
  const body = sent(world, 'POST', ALERTS)[0]
  expect(body).toMatchObject({ name: 'Few visits', config: { type: 'TrendsAlertConfig', series_index: 0 } })
  expect(router.state.location.pathname).toContain('/insights/')
  await user.click(await screen.findByRole('button', { name: 'Alerts and subscriptions' }))
  await user.click(await screen.findByRole('menuitem', { name: 'Its alerts' }))
  expect(await screen.findByText('Only those of one insight are shown.')).toBeTruthy()
  expect(router.state.location.search).toEqual({ tab: 'alerts', insight: body?.insight })
  await user.click(screen.getByRole('button', { name: 'Show all' }))
  await waitFor(() => expect(router.state.location.search).toEqual({ tab: 'alerts' }))
})

test('a dashboard makes a subscription for itself, and no alert', async () => {
  const { user, world } = renderApp('/project/1/dashboard/1')
  await user.click(await screen.findByRole('button', { name: 'Alerts and subscriptions' }))
  await screen.findByRole('menuitem', { name: 'New subscription' })
  expect(screen.queryByRole('menuitem', { name: 'New alert' })).toBeNull()
  await user.click(screen.getByRole('menuitem', { name: 'New subscription' }))
  const dialog = within(await screen.findByRole('dialog', { name: 'New subscription' }))
  expect(await dialog.findByLabelText('Its insights')).toBeTruthy()
  await user.click(dialog.getByRole('button', { name: 'Create subscription' }))
  await waitFor(() => expect(sent(world, 'POST', SUBSCRIPTIONS)).toHaveLength(1))
  expect(sent(world, 'POST', SUBSCRIPTIONS)[0]).toMatchObject({ dashboard: 1 })
  expect(sent(world, 'POST', SUBSCRIPTIONS)[0]).not.toHaveProperty('insight')
})
