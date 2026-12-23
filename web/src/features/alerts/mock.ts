import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Alert, AlertInput, Destination, Subscription, SubscriptionDelivery, SubscriptionInput } from './api'

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString()
const robin = { id: 1, uuid: '0195aaaa-0000-7000-8000-000000000001', first_name: 'Robin Example', email: 'robin@example.com' }

const alert = (id: string, name: string, change: Partial<Alert> = {}): Alert => ({
  id,
  name,
  insight: { id: 11, short_id: 'views001', name: 'Page views' },
  insight_display_name: 'Page views',
  subscribed_users: [robin],
  condition: { type: 'absolute_value' },
  threshold: { configuration: { type: 'absolute', bounds: { lower: 100, upper: null } } },
  config: { type: 'TrendsAlertConfig', series_index: 0, check_ongoing_interval: false },
  detector_config: null,
  calculation_interval: 'daily',
  schedule_start_time: null,
  schedule_restriction: null,
  skip_weekend: false,
  enabled: true,
  created_by: robin,
  created_at: ago(90_000),
  destination_count: 0,
  state: 'Not firing',
  last_value: 340,
  last_checked_at: ago(200),
  last_notified_at: null,
  next_check_at: ago(-1200),
  snoozed_until: null,
  moved_note: null,
  checks: [],
  ...change,
})

const firing = alert('0195cccc-0000-7000-8000-000000000001', 'Too few views', {
  state: 'Firing',
  last_value: 42,
  last_notified_at: ago(200),
  checks: [
    {
      id: 'c1',
      created_at: ago(200),
      calculated_value: 42,
      state: 'Firing',
      error: null,
      triggered_metadata: {
        breaches: ['The insight value (Page views) for previous day (42) is less than lower threshold (100)'],
      },
      deliveries: [
        { channel: 'email', display_label: 'Email: robin@example.com', status: 'accepted', at: ago(199), error: null },
      ],
    },
    {
      id: 'c2',
      created_at: ago(1640),
      calculated_value: 180,
      state: 'Not firing',
      error: null,
      triggered_metadata: null,
      deliveries: [],
    },
  ],
  checks_total: 2,
})

const weekly: Subscription = {
  id: 5,
  resource_type: 'dashboard',
  insight: null,
  insight_short_id: null,
  dashboard: 21,
  resource_name: 'Marketing',
  dashboard_export_insights: [],
  title: 'Monday numbers',
  target_type: 'email',
  target_value: 'robin@example.com,kim@example.com',
  frequency: 'weekly',
  interval: 1,
  byweekday: ['monday'],
  start_date: '2026-01-05T09:00:00Z',
  summary: 'sent every week on monday',
  next_delivery_date: ago(-4000),
  enabled: true,
  moved_note: null,
  needs_address: false,
  created_by: robin,
  created_at: ago(90_000),
}

export const alerts = mockState(() => ({
  items: [firing, alert('0195cccc-0000-7000-8000-000000000002', 'Sign-ups fell')],
  destinations: new Map<string, Destination[]>(),
  subscriptions: [weekly],
  deliveries: [
    {
      id: 'd1',
      trigger_type: 'scheduled',
      status: 'completed',
      recipient_results: [
        { recipient: 'robin@example.com', status: 'success', error: null },
        { recipient: 'kim@example.com', status: 'failed', error: 'cannot send mail: the server refused the message' },
      ],
      error: null,
      created_at: ago(6000),
    },
  ] as SubscriptionDelivery[],
}))

export const mock: MockFeature = (world) => {
  const state = alerts(world)
  const findAlert = (id: string | undefined) => {
    const found = state.items.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const findSubscription = (id: string | undefined) => {
    const found = state.subscriptions.find((item) => String(item.id) === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const change = (item: Alert, body: Partial<AlertInput> & { snoozed_until?: string | null }) => {
    const { insight, subscribed_users, snoozed_until, ...rest } = body
    Object.assign(item, rest)
    if (rest.enabled) item.moved_note = null
    if (insight !== undefined) {
      item.insight = { ...item.insight, id: insight }
    }
    const bounds = item.threshold?.configuration.bounds
    if (!item.detector_config && bounds?.lower == null && bounds?.upper == null) {
      throw fail(400, 'invalid_input', 'Set a lower or an upper limit.', 'threshold')
    }
    if (subscribed_users) item.subscribed_users = subscribed_users.map((uuid) => ({ ...robin, uuid }))
    if (snoozed_until !== undefined) {
      item.snoozed_until = snoozed_until === null ? null : ago(-120)
      item.state = snoozed_until === null ? 'Not firing' : 'Snoozed'
    }
    return item
  }
  const changeSubscription = (item: Subscription, body: Partial<SubscriptionInput>) => {
    const { insight, dashboard, send_test_now: _now, ...rest } = body
    if (rest.target_type === 'slack' && !rest.target_value?.startsWith('https://')) {
      throw fail(400, 'invalid_input', 'The address must start with https:// or http://.', 'target_value')
    }
    if (rest.target_value !== undefined) item.needs_address = false
    Object.assign(item, rest)
    if (rest.enabled) item.moved_note = null
    if (insight !== undefined) Object.assign(item, { insight, dashboard: null, resource_type: 'insight', resource_name: 'Page views' })
    if (dashboard !== undefined) {
      Object.assign(item, { dashboard, insight: null, resource_type: 'dashboard', resource_name: 'Marketing' })
    }
    return item
  }
  return {
    'GET /api/projects/:team/alerts/': () => page(state.items),
    'POST /api/projects/:team/alerts/': ({ body }) => {
      const id = `0195cccc-0000-7000-8000-0000000001${String(state.items.length).padStart(2, '0')}`
      const item = change(alert(id, '', { last_value: null, last_checked_at: null, checks: [] }), body)
      state.items.unshift(item)
      return item
    },
    'GET /api/projects/:team/alerts/:id/': ({ params }) => findAlert(params.id),
    'PATCH /api/projects/:team/alerts/:id/': ({ params, body }) => change(findAlert(params.id), body),
    'DELETE /api/projects/:team/alerts/:id/': ({ params }) => {
      state.items = state.items.filter(({ id }) => id !== params.id)
    },
    'POST /api/projects/:team/alerts/:id/test-delivery/': () => ({ failed_delivery_channels: [] }),
    'GET /api/projects/:team/alerts/:id/destinations/': ({ params }) => state.destinations.get(params.id ?? '') ?? [],
    'POST /api/projects/:team/alerts/:id/destinations/': ({ params, body }) => {
      const list = state.destinations.get(params.id ?? '') ?? []
      const { host } = new URL(String(body.webhook_url))
      const item = { id: `w${list.length}`, type: body.type as Destination['type'], webhook_url: `https://${host}`, needs_address: false }
      state.destinations.set(params.id ?? '', [...list.filter(({ id }) => id !== body.replaces), item])
      return item
    },
    'POST /api/projects/:team/alerts/:id/destinations/delete/': ({ params, body }) => {
      const list = state.destinations.get(params.id ?? '') ?? []
      const ids = body.destination_ids as string[]
      state.destinations.set(params.id ?? '', list.filter(({ id }) => !ids.includes(id)))
    },
    'GET /api/projects/:team/subscriptions/': () => page(state.subscriptions),
    'POST /api/projects/:team/subscriptions/': ({ body }) => {
      const item = changeSubscription({ ...weekly, id: 100 + state.subscriptions.length }, body)
      state.subscriptions.unshift(item)
      return item
    },
    'GET /api/projects/:team/subscriptions/:id/': ({ params }) => findSubscription(params.id),
    'PATCH /api/projects/:team/subscriptions/:id/': ({ params, body }) => {
      const item = findSubscription(params.id)
      if (body.deleted === true) state.subscriptions = state.subscriptions.filter(({ id }) => id !== item.id)
      return changeSubscription(item, body)
    },
    'POST /api/projects/:team/subscriptions/:id/test-delivery/': () => {
      state.deliveries.unshift({
        id: `d${state.deliveries.length + 1}`,
        trigger_type: 'manual',
        status: 'starting',
        recipient_results: [],
        error: null,
        created_at: ago(0),
      })
      return new Response(null, { status: 202 })
    },
    'GET /api/projects/:team/subscriptions/:id/deliveries/': () => page(state.deliveries),
  }
}
