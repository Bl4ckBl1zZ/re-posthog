import { fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { BatchExport, Delivery, Destination, ExportRun, Inputs, Template, TemplateInput } from './api'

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

const destination = (more: Partial<Destination>): Destination => ({
  id: 'a1',
  name: 'New customers',
  description: '',
  template_id: 'slack',
  inputs: { url: { secret: true }, text: '{person.name} signed up' },
  filters: { events: [{ id: 'signed_up', name: 'signed_up', type: 'events' }] },
  enabled: true,
  disabled_reason: null,
  moved_note: null,
  failures: 0,
  failing_since: null,
  created_at: ago(5000),
  updated_at: ago(5000),
  last_day: { sent: 124, failed: 2, pending: 0 },
  ...more,
})

const delivery = (id: number, more: Partial<Delivery>): Delivery => ({
  id,
  event_uuid: `0197-${id}`,
  event: 'signed_up',
  event_timestamp: ago(200 - id * 10),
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
      format: 'parquet',
      bucket: 'lake',
      region: 'eu-central-1',
      endpoint: null,
      prefix: 'events',
      include_events: [],
      exclude_events: [],
      enabled: true,
      disabled_reason: null,
      moved_note: null,
      needs_key: false,
      exported_until: '2026-12-22T00:00:00Z',
      created_at: ago(9000),
      updated_at: ago(9000),
      last_run: run(1),
    },
  ] as BatchExport[],
  runs: [run(1)],
}))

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
      })
      state.items.push(item)
      return Response.json(item, { status: 201 })
    },
    'POST /api/projects/:team/destinations/test': ({ body }) => {
      checkUrl(body['inputs'] as Inputs)
      return { ok: true, error: null, status_code: 200, answer: 'ok', event: 'signed_up', is_example: false }
    },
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
      state.items.splice(state.items.indexOf(find(state.items, params['id'])), 1)
    },
    'GET /api/projects/:team/destinations/:id/deliveries': ({ query }) => {
      const status = query.get('status')
      return { results: state.deliveries.filter((one) => status === null || one.status === status), next: null }
    },
    'POST /api/projects/:team/destinations/:id/deliveries/retry': ({ body }) => {
      const ids = body['ids'] as number[] | undefined
      const again = state.deliveries.filter((one) => (ids ? ids.includes(one.id) : one.status === 'failed'))
      for (const one of again) Object.assign(one, { status: 'pending', attempts: 0, error: null, status_code: null })
      return { count: again.length }
    },
    'GET /api/projects/:team/batch_exports': () => state.exports,
    'POST /api/projects/:team/batch_exports': ({ body }) => {
      const { access_key_id: _id, secret_access_key: _key, ...rest } = body
      const base = { enabled: true, disabled_reason: null, moved_note: null, needs_key: false, last_run: null, exported_until: ago(0) }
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
      state.exports.splice(state.exports.indexOf(find(state.exports, params['id'])), 1)
    },
    'GET /api/projects/:team/batch_exports/:id/runs': () => ({ results: state.runs, next: null }),
    'POST /api/projects/:team/batch_exports/:id/runs': ({ body }) => {
      const days = (Date.parse(String(body['to'])) - Date.parse(String(body['from']))) / 86_400_000
      if (days <= 0) throw fail(400, 'invalid_input', 'There is no whole hour or day in this time.', 'from')
      return { runs: days }
    },
  }
}
