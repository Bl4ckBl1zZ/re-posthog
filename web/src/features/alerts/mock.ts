import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Alert, AlertInput, Destination, NewDestination, Simulation, SimulationInput, Subscription, SubscriptionDelivery, SubscriptionInput } from './api'

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString()
const robin = { id: 1, uuid: '0195aaaa-0000-7000-8000-000000000001', first_name: 'Robin Example', email: 'robin@example.com' }

const alert = (id: string, name: string, change: Partial<Alert> = {}): Alert => ({
  id,
  name,
  // One of the mock of insights, which the form loads.
  insight: { id: 1, short_id: 'insight1', name: 'Visits per day' },
  insight_display_name: 'Visits per day',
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
        breaches: ['The insight value (Visits per day) for previous day (42) is less than lower threshold (100)'],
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
  message: null,
  frequency: 'weekly',
  interval: 1,
  byweekday: ['monday'],
  bysetpos: null,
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
  // Copies, as tests change them.
  items: structuredClone([firing, alert('0195cccc-0000-7000-8000-000000000002', 'Sign-ups fell')]),
  destinations: new Map<string, Destination[]>(),
  subscriptions: [structuredClone(weekly)],
  deleted: [] as Subscription[],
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
      target_type: 'email',
      target_value: 'robin@example.com,kim@example.com',
      scheduled_at: ago(6000),
      finished_at: ago(5999),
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
    // One that is deleted can still be asked for, and brought back.
    const found = [...state.subscriptions, ...state.deleted].find((item) => String(item.id) === id)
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
    if ((rest.target_type ?? item.target_type) !== 'email' && rest.target_value !== undefined && !rest.target_value.startsWith('https://')) {
      throw fail(400, 'invalid_input', 'The address must start with https:// or http://.', 'target_value')
    }
    if (rest.target_value !== undefined) item.needs_address = false
    Object.assign(item, rest)
    if (item.target_type !== 'email' && rest.target_value !== undefined) item.target_value = new URL(item.target_value).origin
    if (rest.enabled) item.moved_note = null
    if (insight !== undefined) Object.assign(item, { insight, dashboard: null, insight_short_id: `insight${insight}`, resource_type: 'insight', resource_name: 'Visits per day' })
    if (dashboard !== undefined) {
      Object.assign(item, { dashboard, insight: null, insight_short_id: null, resource_type: 'dashboard', resource_name: 'Marketing' })
    }
    return item
  }
  const matches = (text: string | null, query: URLSearchParams) => (text ?? '').toLowerCase().includes((query.get('search') ?? '').toLowerCase())
  const isBy = (person: { uuid: string } | null, query: URLSearchParams) => !query.get('created_by') || person?.uuid === query.get('created_by')
  const isAt = (name: string, value: number | string | null, query: URLSearchParams) => !query.get(name) || String(value) === query.get(name)
  /** `-name` is from the last to the first. */
  const sorted = <Row extends object>(rows: Row[], order: string) => {
    const key = order.replace(/^-/, '') as keyof Row
    return rows.toSorted((a, b) => String(a[key] ?? '').localeCompare(String(b[key] ?? '')) * (order.startsWith('-') ? -1 : 1))
  }
  return {
    'GET /api/projects/:team/alerts/': ({ query }) => {
      const found = state.items.filter(
        (item) => matches(item.name, query) && isBy(item.created_by, query) && isAt('insight', item.insight.id, query),
      )
      const order = query.get('order')
      return page(order ? sorted(found, order) : found.toSorted((a, b) => Number(b.state === 'Firing') - Number(a.state === 'Firing')))
    },
    'POST /api/projects/:team/alerts/simulate/': ({ body }) => {
      const { detector_config } = body as unknown as SimulationInput
      if ((detector_config.window ?? 30) > 1000) throw fail(400, 'invalid_input', 'window must be 5 to 1000.', 'detector_config')
      const data = [100, 104, 98, 101, 400, 99]
      const dates = data.map((_, index) => `2026-12-${17 + index}`)
      return {
        data,
        dates,
        scores: data.map((value) => (value === 400 ? 1 : 0.2)),
        triggered_indices: [4],
        triggered_dates: ['2026-12-21'],
        total_points: data.length,
        anomaly_count: 1,
        interval: 'day',
        breakdown_results: null,
      } satisfies Simulation
    },
    'POST /api/projects/:team/alerts/': ({ body: { destinations, ...body } }) => {
      const id = `0195cccc-0000-7000-8000-0000000001${String(state.items.length).padStart(2, '0')}`
      const item = change(alert(id, '', { last_value: null, last_checked_at: null, checks: [] }), body)
      const targets = (destinations ?? []) as NewDestination[]
      state.destinations.set(
        id,
        targets.map(({ type, webhook_url }, index) => ({ id: `n${index}`, type, webhook_url: new URL(webhook_url).origin, needs_address: false })),
      )
      item.destination_count = targets.length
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
    'GET /api/projects/:team/subscriptions/': ({ query }) => {
      const found = state.subscriptions.filter(
        (item) =>
          matches(`${item.title} ${item.resource_name}`, query) &&
          isBy(item.created_by, query) &&
          isAt('insight', item.insight, query) &&
          isAt('dashboard', item.dashboard, query) &&
          isAt('resource_type', item.resource_type, query) &&
          isAt('target_type', item.target_type, query),
      )
      return page(sorted(found, query.get('order') ?? '-created_at'))
    },
    'POST /api/projects/:team/subscriptions/': ({ body }) => {
      const item = changeSubscription({ ...weekly, id: 100 + state.subscriptions.length }, body)
      state.subscriptions.unshift(item)
      return item
    },
    'GET /api/projects/:team/subscriptions/:id/': ({ params }) => findSubscription(params.id),
    'PATCH /api/projects/:team/subscriptions/:id/': ({ params, body }) => {
      const item = findSubscription(params.id)
      const { deleted, ...rest } = body
      if (deleted === true) {
        state.subscriptions = state.subscriptions.filter(({ id }) => id !== item.id)
        state.deleted.push(item)
      }
      if (deleted === false) {
        state.deleted = state.deleted.filter(({ id }) => id !== item.id)
        state.subscriptions.push(item)
      }
      return changeSubscription(item, rest)
    },
    'POST /api/projects/:team/subscriptions/:id/test-delivery/': () => {
      state.deliveries.unshift({
        id: `d${state.deliveries.length + 1}`,
        trigger_type: 'manual',
        status: 'starting',
        recipient_results: [],
        error: null,
        target_type: 'email',
        target_value: 'robin@example.com',
        scheduled_at: null,
        finished_at: null,
        created_at: ago(0),
      })
      return new Response(null, { status: 202 })
    },
    'GET /api/projects/:team/subscriptions/:id/deliveries/': ({ query }) =>
      page(state.deliveries.filter(({ status }) => !query.get('status') || status === query.get('status'))),
  }
}
