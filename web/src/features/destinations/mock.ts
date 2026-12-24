import { fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Backfill, BatchExport, DayCount, Delivery, DeliveryFilters, Destination, ExportPoint, ExportRun, Inputs, MetricPoint, Template, TemplateInput, TestEvent, TestResult } from './api'

const input = (key: string, type: TemplateInput['type'], label: string, more: Partial<TemplateInput> = {}) => ({
  key,
  type,
  label,
  description: '',
  required: false,
  secret: false,
  default: null,
  issue_default: null,
  choices: [],
  ...more,
})

const TEMPLATES: Template[] = [
  {
    id: 'webhook',
    name: 'Webhook',
    description: 'Sends JSON to an address.',
    inputs: [
      input('url', 'string', 'Address', { required: true }),
      input('method', 'choice', 'Method', { default: 'POST', choices: ['POST', 'PUT', 'GET'] }),
      input('body', 'json', 'Body', { default: { event: '{event}', person: '{person}' } }),
      input('headers', 'dictionary', 'Headers', { default: {} }),
      input('secret_headers', 'dictionary', 'Secret headers', { secret: true }),
    ],
  },
  {
    id: 'slack',
    name: 'Slack',
    description: 'Posts to a channel.',
    inputs: [
      input('url', 'string', 'Webhook address', { required: true, secret: true }),
      input('text', 'text', 'Message', { required: true, default: '*{person.name}* did _{event.event}_', issue_default: 'New error: {event.properties.name}' }),
    ],
  },
]

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString()

const ADA = { id: 1, first_name: 'Ada', email: 'ada@example.com' }
const week = (sent: number[], failed: number[] = []): DayCount[] =>
  sent.map((count, index) => ({ day: ago((6 - index) * 1440).slice(0, 10), sent: count, failed: failed[index] ?? 0 }))

const destination = (more: Partial<Destination>): Destination => ({
  id: 'a1',
  name: 'New customers',
  description: '',
  template_id: 'slack',
  inputs: { url: { secret: true }, text: '{person.name} signed up' },
  filters: { events: [{ id: 'signed_up', name: 'signed_up', type: 'events' }] },
  masking: null,
  mappings: [],
  enabled: true,
  disabled_reason: null,
  moved_note: null,
  failures: 0,
  failing_since: null,
  created_by: ADA,
  created_at: ago(5000),
  updated_at: ago(5000),
  last_day: { sent: 124, failed: 2, pending: 0 },
  last_week: week([80, 91, 77, 102, 98, 110, 124], [0, 0, 1, 0, 0, 0, 2]),
  ...more,
})

const delivery = (id: number, more: Partial<Delivery>): Delivery => ({
  id,
  event_uuid: `0197-${id}`,
  event: 'signed_up',
  event_timestamp: ago(200 - id * 10),
  distinct_id: `user-${id}`,
  status: 'sent',
  attempts: 1,
  next_at: ago(1),
  status_code: 200,
  error: null,
  duration_ms: 84,
  created_at: ago(200 - id * 10),
  finished_at: ago(199 - id * 10),
  ...more,
})

const run = (id: number, more: Partial<ExportRun> = {}): ExportRun => ({
  id,
  data_from: '2026-12-21T00:00:00Z',
  data_to: '2026-12-22T00:00:00Z',
  status: 'done',
  attempts: 1,
  rows: 48_210,
  bytes: 9_812_334,
  file: 'events/2026/12/21/2026-12-21T00-00-00Z--2026-12-22T00-00-00Z.parquet',
  error: null,
  created_at: ago(300),
  finished_at: ago(299),
  backfill_id: null,
  ...more,
})

export const destinations = mockState(() => ({
  items: [
    destination({}),
    destination({
      id: 'b2',
      name: 'Orders to the shop',
      template_id: 'webhook',
      inputs: { url: 'https://shop.example.com/hook', method: 'POST', body: { order: '{event.properties.order_id}' } },
      filters: {},
      enabled: false,
      disabled_reason: 'The last 50 attempts failed.',
      failures: 50,
      failing_since: ago(400),
      last_day: { sent: 0, failed: 41, pending: 9 },
      last_week: week([0, 0, 0, 0, 0, 9, 0], [0, 0, 0, 0, 0, 0, 41]),
      created_by: null,
    }),
  ],
  deliveries: [
    delivery(3, {}),
    delivery(2, { status: 'failed', status_code: 404, error: 'The other side refused it: status 404.' }),
    delivery(1, {}),
  ],
  exports: [
    {
      id: 'e1',
      name: 'Data lake',
      interval: 'day',
      timezone: 'UTC',
      start_hour: 0,
      start_day: 0,
      ends_at: null,
      format: 'parquet',
      compression: null,
      encryption: null,
      kms_key_id: null,
      bucket: 'lake',
      region: 'eu-central-1',
      endpoint: null,
      prefix: 'events',
      include_events: [],
      exclude_events: [],
      filters: [],
      enabled: true,
      disabled_reason: null,
      moved_note: null,
      needs_key: false,
      exported_until: '2026-12-22T00:00:00Z',
      created_by: ADA,
      created_at: ago(9000),
      updated_at: ago(9000),
      last_run: run(1),
      last_week: week([1, 1, 1, 1, 1, 1, 1]),
    },
  ] as BatchExport[],
  runs: [
    run(3, { status: 'running', data_from: '2026-12-22T00:00:00Z', data_to: '2026-12-23T00:00:00Z', rows: null, bytes: null, file: null, finished_at: null }),
    run(1),
    run(2, { status: 'failed', data_from: '2026-12-20T00:00:00Z', data_to: '2026-12-21T00:00:00Z', rows: null, bytes: null, file: null, error: 'The store refused it: SlowDown.' }),
  ],
  backfills: [] as Backfill[],
  /** What was deleted, to bring it back. */
  deleted: [] as (Destination | BatchExport)[],
}))

const SAMPLE: TestEvent = {
  uuid: '0197-3',
  event: 'signed_up',
  distinct_id: 'user-3',
  timestamp: '2026-12-22T12:00:00Z',
  properties: { plan: 'pro' },
  person: { id: '0197-9', properties: { email: 'ada@example.com' } },
}

const METRICS: MetricPoint[] = [
  { at: '2026-12-19T23:00:00Z', sent: 98, failed: 0, skipped: 1, pending: 0 },
  // Two days later: nothing came between them.
  { at: '2026-12-21T23:00:00Z', sent: 124, failed: 2, skipped: 0, pending: 3 },
]
const EXPORT_METRICS: ExportPoint[] = [{ at: '2026-12-21T23:00:00Z', done: 1, failed: 0, cancelled: 0, rows: 48_210, bytes: 9_812_334 }]

/** The server never shows secrets. */
function hide(template: string, inputs: Inputs): Inputs {
  const fields = TEMPLATES.find(({ id }) => id === template)?.inputs ?? []
  const secret = new Set(fields.filter((field) => field.secret).map(({ key }) => key))
  return Object.fromEntries(
    Object.entries(inputs)
      .filter(([, value]) => value !== null)
      .map(([key, value]) => [key, secret.has(key) ? { secret: true } : value]),
  )
}

export const mock: MockFeature = (world) => {
  const state = destinations(world)
  const find = <T extends { id: string }>(items: T[], id: string | undefined): T => {
    const item = items.find((one) => one.id === id)
    if (!item) throw fail(404, 'not_found', 'Not found.')
    return item
  }
  const checkUrl = (inputs: Inputs) => {
    if (typeof inputs['url'] === 'string' && !inputs['url'].startsWith('http')) {
      throw fail(400, 'invalid_input', 'The address must start with https:// or http://.', 'inputs.url')
    }
  }
  const matching = ({ status, person, search }: DeliveryFilters) =>
    state.deliveries.filter(
      (one) =>
        (!status || status.split(',').includes(one.status)) &&
        (!person || one.distinct_id === person) &&
        (!search || `${one.id} ${one.event} ${one.error ?? ''}`.toLowerCase().includes(search.toLowerCase())),
    )
  const restore = <T extends Destination | BatchExport>(items: T[], id: string | undefined): T => {
    const item = find(state.deleted, id) as T
    state.deleted.splice(state.deleted.indexOf(item), 1)
    items.push(item)
    return item
  }
  const drop = <T extends Destination | BatchExport>(items: T[], id: string | undefined) => {
    state.deleted.push(...items.splice(items.indexOf(find(items, id)), 1))
  }
  return {
    'GET /api/projects/:team/destination_templates': () => TEMPLATES,
    'GET /api/projects/:team/destinations': () => state.items,
    'POST /api/projects/:team/destinations': ({ body }) => {
      const made = body as unknown as Destination
      checkUrl(made.inputs)
      const item = destination({
        ...made,
        id: `new${state.items.length}`,
        inputs: hide(made.template_id, made.inputs),
        last_day: { sent: 0, failed: 0, pending: 0 },
        last_week: week([0, 0, 0, 0, 0, 0, 0]),
      })
      state.items.push(item)
      return Response.json(item, { status: 201 })
    },
    'POST /api/projects/:team/destinations/sample': ({ body }) => ({ event: { ...SAMPLE, properties: { plan: 'pro', number: body['skip'] } }, is_example: false }),
    'POST /api/projects/:team/destinations/test': ({ body }): TestResult => {
      const inputs = body['inputs'] as Inputs
      checkUrl(inputs)
      const event = body['event'] as TestEvent
      const pretend = body['pretend'] === true
      return {
        ok: true,
        error: null,
        status_code: pretend ? null : 200,
        answer: pretend ? '' : 'ok',
        event: event.event,
        is_example: false,
        is_skipped: false,
        is_pretended: pretend,
        request: { method: 'POST', to: 'https://shop.example.com', headers: [['Content-Type', 'application/json']], body: JSON.stringify({ text: inputs['text'] }) },
      }
    },
    'POST /api/projects/:team/destinations/:id/duplicate': ({ params }) => {
      const from = find(state.items, params['id'])
      const made = { ...from, id: `copy${state.items.length}`, name: `${from.name} (copy)`, enabled: false, disabled_reason: null }
      state.items.push(made)
      return Response.json(made, { status: 201 })
    },
    'POST /api/projects/:team/destinations/:id/restore': ({ params }) => restore(state.items, params['id']),
    'GET /api/projects/:team/destinations/:id/metrics': () => METRICS,
    'GET /api/projects/:team/destinations/:id': ({ params }) => find(state.items, params['id']),
    'PATCH /api/projects/:team/destinations/:id': ({ params, body }) => {
      const item = find(state.items, params['id'])
      const change = body as Partial<Destination>
      if (change.inputs) checkUrl(change.inputs)
      Object.assign(item, change, change.inputs && { inputs: hide(item.template_id, change.inputs) })
      if (change.enabled !== undefined) item.disabled_reason = null
      if (change.enabled) item.moved_note = null
      return item
    },
    'DELETE /api/projects/:team/destinations/:id': ({ params }) => {
      drop(state.items, params['id'])
    },
    'GET /api/projects/:team/destinations/:id/deliveries': ({ query }) => {
      const results = matching(Object.fromEntries(query))
      return { results, next: null, count: query.get('count') === 'true' ? results.length : null }
    },
    'POST /api/projects/:team/destinations/:id/deliveries/retry': ({ body }) => {
      const ids = body['ids'] as number[] | undefined
      const again = ids ? state.deliveries.filter((one) => ids.includes(one.id)) : matching(body['filter'] as DeliveryFilters)
      for (const one of again) Object.assign(one, { status: 'pending', attempts: 0, error: null, status_code: null })
      return { count: again.length }
    },
    'GET /api/projects/:team/batch_exports': () => state.exports,
    'POST /api/projects/:team/batch_exports': ({ body }) => {
      const { access_key_id: _id, secret_access_key: _key, ...rest } = body
      const base = { enabled: true, disabled_reason: null, moved_note: null, needs_key: false, last_run: null, exported_until: ago(0), created_by: ADA }
      const times = { created_at: ago(0), updated_at: ago(0) }
      const item = { ...base, ...times, ...rest, id: `x${state.exports.length}` } as unknown as BatchExport
      state.exports.push(item)
      return Response.json(item, { status: 201 })
    },
    'POST /api/projects/:team/batch_exports/test': ({ body }) =>
      body['bucket'] === 'missing' ? { ok: false, error: 'The bucket does not exist.' } : { ok: true, error: null },
    'GET /api/projects/:team/batch_exports/:id': ({ params }) => find(state.exports, params['id']),
    'PATCH /api/projects/:team/batch_exports/:id': ({ params, body }) => {
      const { access_key_id: _id, secret_access_key: _key, ...rest } = body
      return Object.assign(find(state.exports, params['id']), rest, rest['enabled'] === true && { moved_note: null })
    },
    'DELETE /api/projects/:team/batch_exports/:id': ({ params }) => {
      drop(state.exports, params['id'])
    },
    'POST /api/projects/:team/batch_exports/:id/restore': ({ params }) => restore(state.exports, params['id']),
    'GET /api/projects/:team/batch_exports/:id/metrics': () => EXPORT_METRICS,
    'GET /api/projects/:team/batch_exports/:id/runs': ({ query }) => {
      const [status, backfill] = [query.get('status'), query.get('backfill')]
      const results = state.runs.filter((one) => (!status || status.split(',').includes(one.status)) && (!backfill || String(one.backfill_id) === backfill))
      return { results, next: null }
    },
    'POST /api/projects/:team/batch_exports/:id/runs/:run/retry': ({ params }) => {
      const again = state.runs.find(({ id }) => String(id) === params['run'])
      if (!again) throw fail(404, 'not_found', 'Not found.')
      Object.assign(again, { status: 'waiting', error: null })
    },
    'POST /api/projects/:team/batch_exports/:id/runs/:run/cancel': ({ params }) => {
      const open = state.runs.find(({ id }) => String(id) === params['run'])
      if (!open) throw fail(404, 'not_found', 'Not found.')
      Object.assign(open, { status: 'cancelled' })
    },
    'GET /api/projects/:team/batch_exports/:id/backfills': () => state.backfills,
    'POST /api/projects/:team/batch_exports/:id/backfills/:backfill/cancel': ({ params }) => {
      const open = state.backfills.find(({ id }) => String(id) === params['backfill'])
      if (!open) throw fail(404, 'not_found', 'Not found.')
      Object.assign(open, { status: 'cancelled', finished_at: ago(0) })
    },
    'POST /api/projects/:team/batch_exports/:id/runs': ({ body }) => {
      const [from, to] = [String(body['from']), String(body['to'])]
      const days = (Date.parse(to) - Date.parse(from)) / 86_400_000
      if (days <= 0) throw fail(400, 'invalid_input', 'There is no whole hour, day or week in this time.', 'from')
      const id = state.backfills.length + 1
      state.backfills.unshift({ id, data_from: from, data_to: to, runs: days, finished: 0, failed: 0, rows: 0, status: 'running', created_by: ADA, created_at: ago(0), finished_at: null })
      return { id, runs: days }
    },
  }
}
