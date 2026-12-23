import { infiniteQueryOptions, keepPreviousData, queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { DateRange } from '@/lib/date-range'

/** The endpoints and shapes are those of PostHog, see `crates/logs/src/api`. */

export const LEVELS = ['trace', 'debug', 'info', 'warn', 'error', 'fatal'] as const
export type Level = (typeof LEVELS)[number]

export type FilterType = 'log' | 'log_attribute' | 'log_resource_attribute' | 'span_attribute' | 'span_resource_attribute'

export interface AttributeFilter {
  key: string
  type: FilterType
  operator: string
  value?: string[]
}

export interface LogsFilter {
  dateRange: DateRange
  searchTerm?: string
  severityLevels?: Level[]
  serviceNames?: string[]
  filterGroup?: AttributeFilter[]
  sessionId?: string
  personId?: string
  /** The newest ones without it. */
  orderBy?: 'latest' | 'earliest'
}

export interface Log {
  uuid: string
  timestamp: string
  observed_timestamp: string
  body: string
  severity_text: string
  severity_number: number
  service_name: string
  trace_id: string
  span_id: string
  attributes: Record<string, string>
  resource_attributes: Record<string, string>
  instrumentation_scope: string
  event_name: string
  live_logs_checkpoint: string | null
}

export interface LogsPage {
  results: Log[]
  hasMore: boolean
  nextCursor: string | null
}

const PAGE = 200

const post = <Answer>(teamId: number, path: string, body: unknown, signal?: AbortSignal) =>
  request<Answer>('POST', projectPath(teamId, path), { body, ...(signal && { signal }) })

export const listLogs = (teamId: number, filter: LogsFilter, limit: number, signal: AbortSignal) =>
  post<LogsPage>(teamId, 'logs/query/', { query: { ...filter, limit } }, signal)

export const logsPage = (teamId: number, filter: LogsFilter, after: string | null, limit: number, signal?: AbortSignal) =>
  post<LogsPage>(teamId, 'logs/query/', { query: { ...filter, limit, ...(after !== null && { after }) } }, signal)

export interface Pattern {
  pattern: string
  estimated_count: number
  estimated_error_count: number
  volume_share_pct: number
  last_seen: string
  services: string[]
  match_regex: string | null
}

export const patternsQuery = (teamId: number, filter: LogsFilter) =>
  queryOptions({
    queryKey: ['logs', teamId, 'patterns', filter],
    queryFn: ({ signal }) =>
      post<{ patterns: Pattern[]; scanned_count: number; total_count: number; sampled: boolean }>(
        teamId,
        'logs/patterns/',
        { query: filter },
        signal,
      ),
    placeholderData: keepPreviousData,
  })

export const logsQuery = (teamId: number, filter: LogsFilter) =>
  infiniteQueryOptions({
    queryKey: ['logs', teamId, 'list', filter],
    queryFn: ({ pageParam, signal }) => logsPage(teamId, filter, pageParam, PAGE, signal),
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.nextCursor,
    placeholderData: keepPreviousData,
  })

/** What arrived since the checkpoint of an earlier answer. */
export const newLogs = (teamId: number, filter: LogsFilter, checkpoint: string, signal: AbortSignal) =>
  post<LogsPage>(
    teamId,
    'logs/query/',
    { query: { ...filter, dateRange: { date_from: '-1h', date_to: null }, liveLogsCheckpoint: checkpoint, limit: 500 } },
    signal,
  )

export interface Bar {
  time: string
  count: number
  severity?: string
  service?: string
  status?: string
}

export const logBarsQuery = (teamId: number, filter: LogsFilter) =>
  queryOptions({
    queryKey: ['logs', teamId, 'bars', filter],
    queryFn: ({ signal }) => post<Bar[]>(teamId, 'logs/sparkline/', { query: filter }, signal),
    placeholderData: keepPreviousData,
  })

export const servicesQuery = (teamId: number, filter: LogsFilter) =>
  queryOptions({
    queryKey: ['logs', teamId, 'services', filter],
    queryFn: ({ signal }) =>
      post<{ results: { value: string; count: number }[] }>(
        teamId,
        'logs/facet_values/',
        { query: { ...filter, facetField: 'service_name' } },
        signal,
      ),
    placeholderData: keepPreviousData,
  })

export interface TracesFilter {
  dateRange: DateRange
  serviceNames?: string[]
  statusCodes?: number[]
  filterGroup?: AttributeFilter[]
  sessionId?: string
  /** Only traces whose root fits, unless this is false. */
  rootSpans?: boolean
  orderBy?: 'timestamp' | 'duration'
}

export interface Span {
  uuid: string
  trace_id: string
  span_id: string
  parent_span_id: string
  name: string
  kind: number
  service_name: string
  status_code: number
  status_message: string
  timestamp: string
  end_time: string
  duration_nano: number
  is_root_span: boolean
  attributes: Record<string, string>
  resource_attributes: Record<string, string>
  trace_duration: number
  trace_span_count?: number
  trace_error_count?: number
  self_time_nano?: number
  events?: { name: string; timestamp: string | null; attributes: Record<string, string> }[]
}

interface SpansPage {
  results: Span[]
  hasMore: boolean
  nextCursor: string | null
}

/** By time a list goes on after a trace, by duration after a number of them. */
interface Place {
  after?: string
  offset?: number
}
const FIRST: Place = {}

export const tracesQuery = (teamId: number, filter: TracesFilter) =>
  infiniteQueryOptions({
    queryKey: ['traces', teamId, 'list', filter],
    queryFn: ({ pageParam, signal }: { pageParam: Place; signal: AbortSignal }) =>
      post<SpansPage>(
        teamId,
        'tracing/spans/query/',
        { query: { ...filter, limit: 100, excludeAttributes: true, ...pageParam } },
        signal,
      ),
    initialPageParam: FIRST,
    getNextPageParam: (page, pages): Place | undefined => {
      if (!page.hasMore) return undefined
      return page.nextCursor === null ? { offset: pages.length * 100 } : { after: page.nextCursor }
    },
    placeholderData: keepPreviousData,
  })

export const traceBarsQuery = (teamId: number, filter: TracesFilter) =>
  queryOptions({
    queryKey: ['traces', teamId, 'bars', filter],
    queryFn: ({ signal }) =>
      post<{ results: Bar[] }>(
        teamId,
        'tracing/spans/sparkline/',
        { query: { ...filter, sparklineBreakdownBy: 'status' } },
        signal,
      ),
    placeholderData: keepPreviousData,
  })

interface TracePage {
  results: Span[]
  hasMore: boolean
  nextOffset: number | null
}

export const traceQuery = (teamId: number, traceId: string) =>
  infiniteQueryOptions({
    queryKey: ['traces', teamId, 'one', traceId],
    queryFn: ({ pageParam, signal }) =>
      post<TracePage>(teamId, `tracing/spans/trace/${traceId}/`, { offset: pageParam }, signal),
    initialPageParam: 0,
    getNextPageParam: (page) => page.nextOffset,
  })

export type Product = 'logs' | 'traces'

const suggestPath = (product: Product, what: string) => (product === 'logs' ? `logs/${what}/` : `tracing/spans/${what}/`)

const suggestQuery = (dateRange: DateRange) => ({ dateRange: JSON.stringify(dateRange) })

export const attributeNamesQuery = (
  teamId: number,
  product: Product,
  type: 'log' | 'resource',
  dateRange: DateRange,
  search: string,
) =>
  queryOptions({
    queryKey: ['logs', teamId, 'names', product, type, dateRange, search],
    queryFn: ({ signal }) =>
      request<{ results: { name: string; propertyFilterType: FilterType }[] }>(
        'GET',
        projectPath(teamId, suggestPath(product, 'attributes')),
        { query: { ...suggestQuery(dateRange), attribute_type: type, search, limit: 100 }, signal },
      ),
    placeholderData: keepPreviousData,
  })

export const attributeValuesQuery = (
  teamId: number,
  product: Product,
  type: 'log' | 'resource',
  dateRange: DateRange,
  key: string,
  search: string,
) =>
  queryOptions({
    queryKey: ['logs', teamId, 'values', product, type, dateRange, key, search],
    queryFn: ({ signal }) =>
      request<{ results: { name: string; count: number }[] }>(
        'GET',
        projectPath(teamId, suggestPath(product, 'values')),
        { query: { ...suggestQuery(dateRange), attribute_type: type, key, value: search, limit: 100 }, signal },
      ),
    enabled: key !== '',
    placeholderData: keepPreviousData,
  })

export const spanServicesQuery = (teamId: number, dateRange: DateRange) =>
  queryOptions({
    queryKey: ['traces', teamId, 'services', dateRange],
    queryFn: ({ signal }) =>
      request<{ results: { name: string }[] }>('GET', projectPath(teamId, 'tracing/spans/service-names/'), {
        query: suggestQuery(dateRange),
        signal,
      }),
    placeholderData: keepPreviousData,
  })

export const hasLogsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['logs', teamId, 'any'],
    queryFn: ({ signal }) => request<{ hasLogs: boolean }>('GET', projectPath(teamId, 'logs/has_logs/'), { signal }),
  })

export const hasSpansQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['traces', teamId, 'any'],
    queryFn: ({ signal }) =>
      request<{ hasSpans: boolean }>('GET', projectPath(teamId, 'tracing/spans/has_spans/'), { signal }),
  })

export interface LogsSettings {
  retention_days: number
  traces_retention_days: number
  daily_limit_mb: number | null
  distinct_id_attribute_keys: string[]
  session_id_attribute_keys: string[]
  used_today_bytes: number | null
}

export const settingsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['logs', teamId, 'settings'],
    queryFn: ({ signal }) => request<LogsSettings>('GET', projectPath(teamId, 'logs/settings/'), { signal }),
  })

export const changeSettings = (teamId: number, body: Partial<LogsSettings>) =>
  request<LogsSettings>('PATCH', projectPath(teamId, 'logs/settings/'), { body })

/** The filter as a query that an alert can watch. */
export const alertSql = (teamId: number, filter: LogsFilter, windowMinutes: number) =>
  request<{ query: string }>('POST', projectPath(teamId, 'logs/alert_query/'), {
    body: { query: { ...filter, windowMinutes } },
  })

export interface NewRule {
  name: string
  enabled: boolean
  rule_type: 'severity_sampling' | 'path_drop' | 'rate_limit'
  scope_service: string | null
  /** In PostHog's formats, by the type. */
  config: Record<string, unknown>
}
export interface SamplingRule extends NewRule {
  id: string
  source: 'logs' | 'spans'
}

const rulesPath = 'logs/sampling_rules/'
export const samplingRulesQuery = (teamId: number, source: SamplingRule['source']) =>
  queryOptions({
    queryKey: ['logs', teamId, 'rules', source],
    queryFn: ({ signal }) => request<Page<SamplingRule>>('GET', projectPath(teamId, rulesPath), { query: { source }, signal }),
  })
export const createRule = (teamId: number, body: NewRule) =>
  request<SamplingRule>('POST', projectPath(teamId, rulesPath), { body })
export const changeRule = (teamId: number, id: string, body: Partial<NewRule>) =>
  request<SamplingRule>('PATCH', projectPath(teamId, `${rulesPath}${id}/`), { body })
export const deleteRule = (teamId: number, id: string) =>
  request<void>('DELETE', projectPath(teamId, `${rulesPath}${id}/`))

export interface SavedView {
  id: string
  short_id: string
  name: string
  filters: Record<string, unknown>
  columns?: unknown
}

export const viewsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['logs', teamId, 'views'],
    queryFn: ({ signal }) => request<Page<SavedView>>('GET', projectPath(teamId, 'logs/views/'), { signal }),
  })

export const createView = (teamId: number, body: { name: string; filters: Record<string, unknown>; columns: unknown[] | null }) =>
  request<SavedView>('POST', projectPath(teamId, 'logs/views/'), { body })

export const deleteView = (teamId: number, id: string) =>
  request<void>('DELETE', projectPath(teamId, `logs/views/${id}/`))
