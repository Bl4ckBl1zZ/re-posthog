import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { AttributeFilter, Log, LogsSettings, NewRule, SamplingRule, SavedView, Span } from './api'

export const TRACE_ID = '5B8EFFF798038103D269B633813FC60C'
const NONE = '0'.repeat(32)
const ago = (seconds: number) => new Date(Date.now() - seconds * 1000).toISOString()

export function makeLog(index: number, change: Partial<Log> = {}): Log {
  return {
    uuid: `00000000-0000-7000-8000-${String(index).padStart(12, '0')}`,
    timestamp: ago(index * 7 + 5),
    observed_timestamp: ago(index * 7 + 4),
    body: `GET /products/${index} 200`,
    severity_text: 'info',
    severity_number: 9,
    service_name: 'shop',
    trace_id: NONE,
    span_id: '0'.repeat(16),
    attributes: { 'http.status_code': '200' },
    resource_attributes: { 'service.name': 'shop', 'host.name': 'web-1' },
    instrumentation_scope: 'http@1.0',
    event_name: '',
    live_logs_checkpoint: ago(3),
    ...change,
  }
}

function makeSpan(id: number, parent: number, name: string, start: number, milliseconds: number, change: Partial<Span> = {}): Span {
  const hex = (value: number) => value.toString(16).toUpperCase().padStart(16, '0')
  const began = Date.now() - 60_000 + start
  return {
    uuid: `00000000-0000-7000-9000-${String(id).padStart(12, '0')}`,
    trace_id: TRACE_ID,
    span_id: hex(id),
    parent_span_id: hex(parent),
    name,
    kind: 2,
    service_name: 'shop',
    status_code: 0,
    status_message: '',
    timestamp: new Date(began).toISOString(),
    end_time: new Date(began + milliseconds).toISOString(),
    duration_nano: milliseconds * 1e6,
    is_root_span: parent === 0,
    attributes: { 'http.route': '/checkout' },
    resource_attributes: { 'service.name': 'shop' },
    trace_duration: milliseconds * 1e6,
    self_time_nano: milliseconds * 1e6,
    events: [],
    ...change,
  }
}

/** Tests can look at this and change it. */
export const logs = mockState((): { logs: Log[]; spans: Span[]; settings: LogsSettings; views: SavedView[]; rules: SamplingRule[] } => ({
  logs: [
    makeLog(0, {
      body: '{"message":"Payment failed","code":402}',
      severity_text: 'error',
      service_name: 'payments',
      trace_id: TRACE_ID,
      span_id: '0000000000000003',
      attributes: { posthogDistinctId: 'ann', sessionId: 'session-1', 'payment.provider': 'stripe' },
    }),
    makeLog(1, { severity_text: 'warn', body: 'The cache is slow' }),
    ...Array.from({ length: 30 }, (_, index) => makeLog(index + 2)),
  ],
  spans: [
    makeSpan(1, 0, 'POST /checkout', 0, 420),
    makeSpan(2, 1, 'load cart', 10, 90, { kind: 3 }),
    makeSpan(3, 1, 'charge card', 110, 280, {
      service_name: 'payments',
      status_code: 2,
      status_message: 'The card was declined',
      events: [{ name: 'exception', timestamp: ago(59), attributes: { 'exception.type': 'CardError' } }],
    }),
    makeSpan(4, 3, 'POST api.stripe.com', 120, 260, { service_name: 'payments', kind: 3 }),
  ],
  settings: {
    retention_days: 14,
    traces_retention_days: 14,
    daily_limit_mb: null,
    distinct_id_attribute_keys: [],
    session_id_attribute_keys: [],
    used_today_bytes: 5 * 2 ** 20,
  },
  views: [],
  rules: [],
}))

interface Query {
  searchTerm?: string
  severityLevels?: string[]
  serviceNames?: string[]
  filterGroup?: AttributeFilter[]
  sessionId?: string
  limit?: number
  after?: string
  liveLogsCheckpoint?: string
  rootSpans?: boolean
  statusCodes?: number[]
}

function fits(log: Log, query: Query): boolean {
  const { searchTerm, severityLevels, serviceNames, filterGroup = [], sessionId } = query
  return (
    (!searchTerm || log.body.toLowerCase().includes(searchTerm.toLowerCase())) &&
    (!severityLevels || severityLevels.includes(log.severity_text)) &&
    (!serviceNames || serviceNames.includes(log.service_name)) &&
    (!sessionId || log.attributes.sessionId === sessionId) &&
    (!query.liveLogsCheckpoint || log.observed_timestamp >= query.liveLogsCheckpoint) &&
    filterGroup.every(({ key, type, value }) => {
      if (key === 'message') return value?.includes(log.body)
      if (type === 'log') return value?.includes(log.span_id)
      return value?.includes((type === 'log_attribute' ? log.attributes : log.resource_attributes)[key] ?? '')
    })
  )
}

/** Twelve bars of five minutes. */
function bars<Item extends { timestamp: string }>(items: Item[], name: string, part: (item: Item) => string) {
  const step = 300_000
  const last = Math.floor(Date.now() / step)
  return Array.from({ length: 13 }, (_, index) => last - 12 + index).flatMap((bar) => {
    const inside = items.filter(({ timestamp }) => Math.floor(Date.parse(timestamp) / step) === bar)
    const time = new Date(bar * step).toISOString()
    const parts = [...new Set(inside.map(part))]
    if (parts.length === 0) return [{ time, [name]: '(no value)', count: 0 }]
    return parts.map((one) => ({ time, [name]: one, count: inside.filter((item) => part(item) === one).length }))
  })
}

const names = (keys: string[], type: string) => ({
  results: [...new Set(keys)].map((name) => ({ name, propertyFilterType: type, matchedOn: 'key' })),
  count: keys.length,
})

export const mock: MockFeature = (world) => {
  const state = logs(world)
  const query = (body: Record<string, unknown>) => (body.query ?? {}) as Query
  const values = (all: Record<string, string>[], key: string) => ({
    results: [...new Set(all.map((one) => one[key]).filter(Boolean))].map((name) => ({ id: name, name, count: 1 })),
    refreshing: false,
  })
  return {
    'POST /api/projects/:team/logs/query/': ({ body }) => {
      const wanted = query(body)
      if (wanted.filterGroup?.some(({ operator, value }) => operator === 'regex' && value?.[0] === '([')) {
        throw fail(400, 'invalid_input', 'The regular expression is not valid.')
      }
      const found = state.logs
        .filter((log) => fits(log, wanted))
        .sort((a, b) => (a.timestamp < b.timestamp ? 1 : -1))
      const start = Number(wanted.after ?? 0)
      const end = start + (wanted.limit ?? 100)
      const hasMore = end < found.length
      return { query: wanted, results: found.slice(start, end), hasMore, nextCursor: hasMore ? String(end) : null }
    },
    'POST /api/projects/:team/logs/sparkline/': ({ body }) =>
      bars(state.logs.filter((log) => fits(log, query(body))), 'severity', (log) => log.severity_text),
    'POST /api/projects/:team/logs/facet_values/': () => ({
      results: [...new Set(state.logs.map(({ service_name }) => service_name))].map((value) => ({
        value,
        count: state.logs.filter((log) => log.service_name === value).length,
      })),
    }),
    'GET /api/projects/:team/logs/attributes/': ({ query: sent }) => {
      const isResource = sent.get('attribute_type') === 'resource'
      const keys = state.logs.flatMap((log) => Object.keys(isResource ? log.resource_attributes : log.attributes))
      return names(keys, isResource ? 'log_resource_attribute' : 'log_attribute')
    },
    'GET /api/projects/:team/logs/values/': ({ query: sent }) => {
      const isResource = sent.get('attribute_type') === 'resource'
      return values(state.logs.map((log) => (isResource ? log.resource_attributes : log.attributes)), sent.get('key') ?? '')
    },
    'GET /api/projects/:team/logs/has_logs/': () => ({ hasLogs: state.logs.length > 0 }),
    'GET /api/projects/:team/logs/settings/': () => state.settings,
    'PATCH /api/projects/:team/logs/settings/': ({ body }) => {
      if (Number(body.retention_days) > 3650) {
        throw fail(400, 'invalid_input', 'Use 1 to 3650 days.', 'retention_days')
      }
      return Object.assign(state.settings, body)
    },
    'POST /api/projects/:team/logs/alert_query/': () => ({ query: 'SELECT count() AS logs FROM logs' }),
    'POST /api/projects/:team/logs/patterns/': ({ body }) => {
      const found = state.logs.filter((log) => fits(log, query(body)))
      const texts = [...new Set(found.map((log) => log.body))]
      return {
        patterns: texts.map((text) => {
          const own = found.filter((log) => log.body === text)
          return {
            pattern: text.replaceAll(/\d+/g, '<num>'),
            estimated_count: own.length,
            estimated_error_count: own.filter((log) => log.severity_text === 'error').length,
            volume_share_pct: (own.length / found.length) * 100,
            last_seen: own[0]?.timestamp ?? '',
            services: [...new Set(own.map((log) => log.service_name))],
            match_regex: text,
          }
        }),
        scanned_count: found.length,
        total_count: found.length,
        sampled: false,
      }
    },
    'GET /api/projects/:team/logs/sampling_rules/': ({ query: sent }) =>
      page(state.rules.filter(({ source }) => source === sent.get('source'))),
    'POST /api/projects/:team/logs/sampling_rules/': ({ body }) => {
      const rule: SamplingRule = { ...(body as unknown as NewRule), id: `rule${state.rules.length + 1}`, source: 'logs' }
      state.rules.push(rule)
      return Response.json(rule, { status: 201 })
    },
    'PATCH /api/projects/:team/logs/sampling_rules/:id/': ({ params, body }) => {
      const rule = state.rules.find(({ id }) => id === params.id)
      return rule === undefined ? new Response(null, { status: 404 }) : Object.assign(rule, body)
    },
    'DELETE /api/projects/:team/logs/sampling_rules/:id/': ({ params }) => {
      state.rules = state.rules.filter(({ id }) => id !== params.id)
    },
    'GET /api/projects/:team/logs/views/': () => page(state.views),
    'POST /api/projects/:team/logs/views/': ({ body }) => {
      const id = `view${state.views.length + 1}`
      const view = { id, short_id: id, name: String(body.name), filters: body.filters as SavedView['filters'], columns: body.columns }
      state.views.push(view)
      return view
    },
    'DELETE /api/projects/:team/logs/views/:id/': ({ params }) => {
      state.views = state.views.filter(({ short_id }) => short_id !== params.id)
    },
    'POST /api/projects/:team/tracing/spans/query/': ({ body }) => {
      const wanted = query(body)
      const fitting = state.spans.filter(
        (span) =>
          (!wanted.statusCodes || wanted.statusCodes.includes(span.status_code)) &&
          (!wanted.serviceNames || wanted.serviceNames.includes(span.service_name)),
      )
      const ids = new Set(fitting.map(({ trace_id }) => trace_id))
      const roots = state.spans.filter((span) => span.is_root_span && ids.has(span.trace_id))
      const results = roots.map((root) => {
        const all = state.spans.filter(({ trace_id }) => trace_id === root.trace_id)
        const failed = all.filter(({ status_code }) => status_code === 2)
        return { ...root, trace_span_count: all.length, trace_error_count: failed.length }
      })
      return { results, hasMore: false, nextCursor: null }
    },
    'POST /api/projects/:team/tracing/spans/trace/:id/': ({ params }) => ({
      results: state.spans.filter(({ trace_id }) => trace_id === params.id?.toUpperCase()),
      hasMore: false,
      nextOffset: null,
    }),
    'POST /api/projects/:team/tracing/spans/sparkline/': () => ({
      results: bars(state.spans.filter(({ is_root_span }) => is_root_span), 'status', () => 'ok'),
    }),
    'GET /api/projects/:team/tracing/spans/service-names/': () => ({
      results: [...new Set(state.spans.map(({ service_name }) => service_name))].map((name) => ({ name })),
    }),
    'GET /api/projects/:team/tracing/spans/attributes/': ({ query: sent }) => {
      const isResource = sent.get('attribute_type') === 'resource'
      const keys = state.spans.flatMap((span) => Object.keys(isResource ? span.resource_attributes : span.attributes))
      return names(keys, isResource ? 'span_resource_attribute' : 'span_attribute')
    },
    'GET /api/projects/:team/tracing/spans/values/': ({ query: sent }) => {
      const isResource = sent.get('attribute_type') === 'resource'
      return values(state.spans.map((span) => (isResource ? span.resource_attributes : span.attributes)), sent.get('key') ?? '')
    },
    'GET /api/projects/:team/tracing/spans/has_spans/': () => ({ hasSpans: state.spans.length > 0 }),
  }
}
