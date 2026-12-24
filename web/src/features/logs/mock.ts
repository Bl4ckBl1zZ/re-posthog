import { fail, type MockFeature, page } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { AttributeFilter, GroupKey, Log, LogsSettings, NewRule, Product, SamplingRule, SavedView, Span } from './api'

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
export const logs = mockState((): { logs: Log[]; spans: Span[]; settings: LogsSettings; views: SavedView[]; traceViews: SavedView[]; rules: SamplingRule[] } => ({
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
  traceViews: [],
  rules: [],
}))

interface Query {
  dateRange?: { date_from: string | null; date_to: string | null }
  searchTerm?: string
  severityLevels?: string[]
  serviceNames?: string[]
  filterGroup?: AttributeFilter[]
  sessionId?: string
  personId?: string
  logId?: string
  limit?: number
  after?: string
  orderBy?: string
  orderDirection?: string
  liveLogsCheckpoint?: string
  rootSpans?: boolean
  flatSpans?: boolean
  statusCodes?: number[]
  groupBys?: GroupKey[]
  facetField?: string
  facetAttribute?: string
  facetResourceAttribute?: string
  facetSearch?: string
  compareDateRange?: unknown
  threshold?: number
}

function passes(value: string | undefined, { operator, value: wanted = [] }: AttributeFilter): boolean {
  if (operator === 'is_set') return !!value
  if (operator === 'is_not_set') return !value
  if (operator === 'exact') return wanted.includes(value ?? '')
  if (operator === 'is_not') return !wanted.includes(value ?? '')
  if (operator === 'gte') return Number(value) >= Number(wanted[0])
  if (operator === 'lt') return Number(value) < Number(wanted[0])
  // Good enough for `regex` and `icontains` of the tests.
  return wanted.some((one) => (value ?? '').includes(one))
}

const columnOf = (log: Log, key: string) =>
  ({ message: log.body, service_name: log.service_name, severity_text: log.severity_text, trace_id: log.trace_id, span_id: log.span_id, event_name: log.event_name })[key]

const isSince = (time: string, from: string | null | undefined) => !from || from.startsWith('-') || time >= from
const isUntil = (time: string, to: string | null | undefined) => !to || time <= to

function fits(log: Log, query: Query): boolean {
  const { searchTerm, severityLevels, serviceNames, filterGroup = [], sessionId, personId, dateRange } = query
  return (
    (!query.logId || log.uuid === query.logId) &&
    isSince(log.timestamp, dateRange?.date_from) &&
    isUntil(log.timestamp, dateRange?.date_to) &&
    (!searchTerm || log.body.toLowerCase().includes(searchTerm.toLowerCase())) &&
    (!severityLevels || severityLevels.includes(log.severity_text)) &&
    (!serviceNames || serviceNames.includes(log.service_name)) &&
    (!sessionId || log.attributes.sessionId === sessionId) &&
    (!personId || log.attributes.posthogDistinctId === personId) &&
    (!query.liveLogsCheckpoint || log.observed_timestamp >= query.liveLogsCheckpoint) &&
    filterGroup.every((filter) => {
      if (filter.type === 'log') return passes(columnOf(log, filter.key), filter)
      return passes((filter.type === 'log_attribute' ? log.attributes : log.resource_attributes)[filter.key], filter)
    })
  )
}

function fitsSpan(span: Span, { searchTerm, serviceNames, statusCodes, filterGroup = [], sessionId, dateRange }: Query): boolean {
  const own: Record<string, string> = { name: span.name, trace_id: span.trace_id, span_id: span.span_id, duration_nano: String(span.duration_nano) }
  return (
    isSince(span.timestamp, dateRange?.date_from) &&
    isUntil(span.timestamp, dateRange?.date_to) &&
    (!searchTerm || span.trace_id === searchTerm.toUpperCase() || span.name.toLowerCase().includes(searchTerm.toLowerCase())) &&
    (!statusCodes || statusCodes.includes(span.status_code)) &&
    (!serviceNames || serviceNames.includes(span.service_name)) &&
    (!sessionId || span.attributes.sessionId === sessionId) &&
    filterGroup.every((filter) => {
      if (filter.type === 'span') return passes(own[filter.key], filter)
      return passes((filter.type === 'span_attribute' ? span.attributes : span.resource_attributes)[filter.key], filter)
    })
  )
}

/** 1, 2 or 5 with zeros, as on the server. */
function bucketOf(nanos: number): number {
  const decade = 10 ** Math.floor(Math.log10(Math.max(1, nanos)))
  const digit = nanos / decade
  return decade * (digit >= 5 ? 5 : digit >= 2 ? 2 : 1)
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
  // The errors next to a log. Other queries on exceptions are answered by their features.
  answerQueries(world, 'logs', {
    HogQLQuery: ({ query: sql, values }) => {
      if (String(sql).includes('FROM logs')) {
        return { columns: ['service_name', 'logs'], types: [['service_name', 'String'], ['logs', 'UInt64']], results: [['shop', 31], ['payments', 1]] }
      }
      if (!String(sql).includes('$exception_values, 1') || !String(sql).includes('{small}')) return undefined
      const { id } = values as { id: string }
      const results = [TRACE_ID, 'session-1'].includes(id) ? [['e1', ago(5), 'CardError', 'The card was declined', null]] : []
      return { columns: ['uuid', 'timestamp', 'type', 'message', 'issue'], types: [], results }
    },
  })
  const query = (body: Record<string, unknown>) => (body.query ?? {}) as Query
  const values = (all: Record<string, string>[], key: string) => ({
    results: [...new Set(all.map((one) => one[key]).filter(Boolean))].map((name) => ({ id: name, name, count: 1 })),
    refreshing: false,
  })
  const views = (product: Product): ReturnType<MockFeature> => {
    const key = product === 'logs' ? 'views' : 'traceViews'
    const path = `/api/projects/:team/${product === 'logs' ? 'logs' : 'tracing'}/views/` as const
    return {
      [`GET ${path}`]: () => page(state[key]),
      [`POST ${path}`]: ({ body }: { body: Record<string, unknown> }) => {
        const id = `view${state[key].length + 1}`
        const view: SavedView = {
          id,
          short_id: id,
          name: String(body.name),
          filters: body.filters as SavedView['filters'],
          columns: body.columns,
          created_at: ago(0),
          created_by: { id: 1, first_name: 'Robin Example', email: 'robin@example.com' },
        }
        state[key].push(view)
        return view
      },
      [`DELETE ${path}:id/`]: ({ params }: { params: Record<string, string> }) => {
        state[key] = state[key].filter(({ short_id }) => short_id !== params.id)
      },
    }
  }
  return {
    'POST /api/projects/:team/logs/query/': ({ body }) => {
      const wanted = query(body)
      if (wanted.filterGroup?.some(({ operator, value }) => operator === 'regex' && value?.[0] === '([')) {
        throw fail(400, 'invalid_input', 'The regular expression is not valid.')
      }
      const direction = wanted.orderBy === 'earliest' ? -1 : 1
      const found = state.logs
        .filter((log) => fits(log, wanted))
        .sort((a, b) => (a.timestamp < b.timestamp ? direction : -direction))
      const start = Number(wanted.after ?? 0)
      const end = start + (wanted.limit ?? 100)
      const hasMore = end < found.length
      return { query: wanted, results: found.slice(start, end), hasMore, nextCursor: hasMore ? String(end) : null }
    },
    'POST /api/projects/:team/logs/sparkline/': ({ body }) =>
      bars(state.logs.filter((log) => fits(log, query(body))), 'severity', (log) => log.severity_text),
    'POST /api/projects/:team/logs/facet_values/': ({ body }) => {
      const { severityLevels: _levels, serviceNames: _services, facetField, facetAttribute, facetResourceAttribute, facetSearch = '', ...rest } = query(body)
      const read = (log: Log) =>
        facetAttribute !== undefined
          ? log.attributes[facetAttribute]
          : facetResourceAttribute !== undefined
            ? log.resource_attributes[facetResourceAttribute]
            : columnOf(log, facetField ?? 'service_name')
      const counts = new Map<string, number>()
      for (const log of state.logs) {
        const value = read(log)
        if (value !== undefined && value.includes(facetSearch) && fits(log, rest)) counts.set(value, (counts.get(value) ?? 0) + 1)
      }
      return { results: [...counts].map(([value, count]) => ({ value, count })) }
    },
    'POST /api/projects/:team/logs/count/': ({ body }) => ({ count: state.logs.filter((log) => fits(log, query(body))).length }),
    'POST /api/projects/:team/logs/group_by/': ({ body }) => {
      const wanted = query(body)
      const found = state.logs.filter((log) => fits(log, wanted))
      const groups = new Map<string, { values: string[]; log_count: number; error_count: number; last_seen: string }>()
      for (const log of found) {
        const values = (wanted.groupBys ?? []).map(({ type, key }) =>
          type === 'log' ? (columnOf(log, key) ?? '') : ((type === 'log_attribute' ? log.attributes : log.resource_attributes)[key] ?? ''),
        )
        const group = groups.get(JSON.stringify(values)) ?? { values, log_count: 0, error_count: 0, last_seen: '' }
        groups.set(JSON.stringify(values), group)
        group.log_count += 1
        group.error_count += log.severity_text === 'error' ? 1 : 0
        if (log.timestamp > group.last_seen) group.last_seen = log.timestamp
      }
      const by = (wanted.orderBy ?? 'log_count') as 'log_count' | 'error_count' | 'last_seen'
      const sign = wanted.orderDirection === 'ASC' ? 1 : -1
      const results = [...groups.values()].sort((a, b) => (a[by] < b[by] ? -sign : sign))
      return { results, group_count: results.length, log_count: found.length }
    },
    'POST /api/projects/:team/logs/simulate_alert/': ({ body }) => {
      const limit = query(body).threshold ?? 0
      const points = Array.from({ length: 48 }, (_, index) => ({ time: ago((47 - index) * 1800), count: index === 30 ? limit + 20 : 3, firing: index === 30 }))
      return {
        points,
        incidents: [{ from: ago(17 * 1800), to: ago(16 * 1800), worst: limit + 20 }],
        fire_count: 1,
        resolve_count: 1,
        firing_seconds: 1800,
      }
    },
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
            first_seen: own.at(-1)?.timestamp ?? '',
            last_seen: own[0]?.timestamp ?? '',
            examples: own.slice(0, 3).map(({ body: text, severity_text, service_name, timestamp }) => ({ body: text, severity_text, service_name, timestamp })),
            trend: Array.from({ length: 24 }, (_, index) => (index % 5 === 0 ? own.length : 0)),
            // Before, there were half as many of all but one.
            baseline_count: query(body).compareDateRange ? (text === 'The cache is slow' ? 0 : own.length / 2) : null,
            services: [...new Set(own.map((log) => log.service_name))],
            match_regex: text,
          }
        }),
        scanned_count: found.length,
        total_count: found.length,
        sampled: false,
        baseline_total_count: query(body).compareDateRange ? found.length / 2 : null,
      }
    },
    'GET /api/projects/:team/logs/sampling_rules/': ({ query: sent }) =>
      page(state.rules.filter(({ source }) => source === sent.get('source'))),
    'POST /api/projects/:team/logs/sampling_rules/': ({ body }) => {
      const own = { id: `rule${state.rules.length + 1}`, source: 'logs' as const, scope_path_pattern: null, dropped_24h: 0 }
      const rule: SamplingRule = { ...(body as unknown as NewRule), ...own }
      state.rules.push(rule)
      return Response.json(rule, { status: 201 })
    },
    'POST /api/projects/:team/logs/sampling_rules/reorder/': ({ query: sent, body }) => {
      const source = sent.get('source')
      const ids = body.ordered_ids as string[]
      const own = ids.flatMap((id) => state.rules.filter((rule) => rule.id === id))
      state.rules = [...own, ...state.rules.filter((rule) => rule.source !== source)]
      return page(own)
    },
    'GET /api/projects/:team/logs/sampling_rules/:id/': ({ params }) =>
      state.rules.find(({ id }) => id === params.id) ?? new Response(null, { status: 404 }),
    'PATCH /api/projects/:team/logs/sampling_rules/:id/': ({ params, body }) => {
      const rule = state.rules.find(({ id }) => id === params.id)
      return rule === undefined ? new Response(null, { status: 404 }) : Object.assign(rule, body)
    },
    'DELETE /api/projects/:team/logs/sampling_rules/:id/': ({ params }) => {
      state.rules = state.rules.filter(({ id }) => id !== params.id)
    },
    ...views('logs'),
    ...views('traces'),
    'POST /api/projects/:team/tracing/spans/query/': ({ body }) => {
      const wanted = query(body)
      const sign = wanted.orderDirection === 'ASC' ? 1 : -1
      const ordered = (spans: Span[]) =>
        spans.sort((a, b) => sign * (wanted.orderBy === 'duration' ? a.duration_nano - b.duration_nano : a.timestamp < b.timestamp ? -1 : 1))
      const fitting = state.spans.filter((span) => fitsSpan(span, wanted))
      if (wanted.flatSpans) return { results: ordered(fitting), hasMore: false, nextCursor: null }
      const ids = new Set(fitting.map(({ trace_id }) => trace_id))
      const roots = state.spans.filter((span) => span.is_root_span && ids.has(span.trace_id))
      const results = roots.map((root) => {
        const all = state.spans.filter(({ trace_id }) => trace_id === root.trace_id)
        const failed = all.filter(({ status_code }) => status_code === 2)
        return { ...root, trace_span_count: all.length, trace_error_count: failed.length }
      })
      return { results: ordered(results), hasMore: false, nextCursor: null }
    },
    'POST /api/projects/:team/tracing/spans/count/': ({ body }) => {
      const found = state.spans.filter((span) => fitsSpan(span, query(body)))
      return { count: found.length, traceCount: new Set(found.map(({ trace_id }) => trace_id)).size }
    },
    'POST /api/projects/:team/tracing/spans/operations/': ({ body }) => {
      const wanted = query(body)
      // An exact end is a time to compare with: everything was twice as fast then.
      const factor = wanted.dateRange?.date_to ? 0.5 : 1
      const found = state.spans.filter((span) => fitsSpan(span, { ...wanted, dateRange: { date_from: null, date_to: null } }))
      const results = found.map((span) => ({
        service_name: span.service_name,
        name: span.name,
        count: 120,
        error_count: span.status_code === 2 ? 12 : 0,
        p50_duration_nano: span.duration_nano * 0.6 * factor,
        p95_duration_nano: span.duration_nano * factor,
        p99_duration_nano: span.duration_nano * 1.2 * factor,
        p999_duration_nano: span.duration_nano * 1.5 * factor,
        total_duration_nano: span.duration_nano * 120 * factor,
      }))
      return { results, seconds: 3600, hasMore: false }
    },
    'POST /api/projects/:team/tracing/spans/latency-heatmap/': ({ body }) => {
      const found = state.spans.filter((span) => fitsSpan(span, query(body)))
      const results = found.map((span) => ({
        time: Math.floor(Date.parse(span.timestamp) / 60_000) * 60,
        bucket_ns: bucketOf(span.duration_nano),
        count: 1,
        error_count: span.status_code === 2 ? 1 : 0,
      }))
      return { step: 60, from: ago(3600), to: ago(0), results }
    },
    'POST /api/projects/:team/tracing/spans/duration-histogram/': ({ body }) => ({
      results: state.spans
        .filter((span) => fitsSpan(span, query(body)))
        .map((span) => ({ bucket_ns: bucketOf(span.duration_nano), service: span.service_name, count: 1 })),
    }),
    'POST /api/projects/:team/tracing/spans/trace/:id/': ({ params }) => ({
      results: state.spans.filter(({ trace_id }) => trace_id === params.id?.toUpperCase()),
      hasMore: false,
      nextOffset: null,
    }),
    'POST /api/projects/:team/tracing/spans/sparkline/': ({ body }) => ({
      results: bars(state.spans.filter((span) => fitsSpan(span, query(body))), 'status', ({ status_code }) => (status_code === 2 ? 'error' : 'ok')),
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
