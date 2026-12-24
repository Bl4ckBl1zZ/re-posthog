import { infiniteQueryOptions, keepPreviousData, queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { DateRange } from '@/lib/date-range'

/** The endpoints and shapes are those of PostHog, see `crates/logs/src/api`. */

export const LEVELS = ['trace', 'debug', 'info', 'warn', 'error', 'fatal'] as const
export type Level = (typeof LEVELS)[number]

export type FilterType =
  | 'log'
  | 'log_attribute'
  | 'log_resource_attribute'
  | 'span'
  | 'span_attribute'
  | 'span_resource_attribute'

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
  /** Only the log with this id. */
  logId?: string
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

/** As many as PostHog loads at once. */
export const PAGE = 250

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
  first_seen: string
  last_seen: string
  services: string[]
  examples: { body: string; severity_text: string; service_name: string; timestamp: string }[]
  match_regex: string | null
  /** Counts in equal parts of the time. */
  trend: number[]
  /** Its count in the other time. Null if none was asked for. */
  baseline_count: number | null
}

export interface PatternsAnswer {
  patterns: Pattern[]
  scanned_count: number
  total_count: number
  sampled: boolean
  baseline_total_count: number | null
}

/** `other` is a time to compare with. */
export const patternsQuery = (teamId: number, filter: LogsFilter, other: DateRange | null = null) =>
  queryOptions({
    queryKey: ['logs', teamId, 'patterns', filter, other],
    queryFn: ({ signal }) =>
      post<PatternsAnswer>(
        teamId,
        'logs/patterns/',
        { query: { ...filter, ...(other && { compareDateRange: other }) } },
        signal,
      ),
    placeholderData: keepPreviousData,
  })

/** What logs can be grouped by. */
export interface GroupKey {
  type: 'log' | 'log_attribute' | 'log_resource_attribute'
  key: string
}
export type GroupOrder = 'log_count' | 'error_count' | 'last_seen'
export interface LogGroup {
  /** One for each key. Empty if the logs do not have it. */
  values: string[]
  log_count: number
  error_count: number
  last_seen: string
}

export const groupsQuery = (
  teamId: number,
  filter: LogsFilter,
  groupBys: GroupKey[],
  sort: { by: GroupOrder; descending: boolean },
  limit: number,
) =>
  queryOptions({
    queryKey: ['logs', teamId, 'groups', filter, groupBys, sort, limit],
    queryFn: ({ signal }) =>
      post<{ results: LogGroup[]; group_count: number; log_count: number }>(
        teamId,
        'logs/group_by/',
        { query: { ...filter, groupBys, orderBy: sort.by, orderDirection: sort.descending ? 'DESC' : 'ASC', limit } },
        signal,
      ),
    enabled: groupBys.length > 0,
    placeholderData: keepPreviousData,
  })

export const logCountQuery = (teamId: number, filter: LogsFilter) =>
  queryOptions({
    queryKey: ['logs', teamId, 'count', filter],
    queryFn: ({ signal }) => post<{ count: number }>(teamId, 'logs/count/', { query: filter }, signal),
    placeholderData: keepPreviousData,
  })

/** The log of a link, which can be far from what the list shows. */
export const oneLogQuery = (teamId: number, id: string, dateRange: DateRange) =>
  queryOptions({
    queryKey: ['logs', teamId, 'one', id, dateRange],
    queryFn: async ({ signal }) => {
      const query = { logId: id, dateRange, limit: 1 }
      return (await post<LogsPage>(teamId, 'logs/query/', { query }, signal)).results[0] ?? null
    },
    staleTime: Infinity,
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

export interface FacetValue {
  value: string
  count: number
}

/** The values of a column or an attribute, each with the number of logs. */
export const facetQuery = (
  teamId: number,
  filter: LogsFilter,
  facet: { facetField: string } | { facetAttribute: string } | { facetResourceAttribute: string },
  search: string,
) =>
  queryOptions({
    queryKey: ['logs', teamId, 'facet', facet, filter, search],
    queryFn: ({ signal }) =>
      post<{ results: FacetValue[] }>(
        teamId,
        'logs/facet_values/',
        { query: { ...filter, ...facet, ...(search !== '' && { facetSearch: search }) } },
        signal,
      ),
    placeholderData: keepPreviousData,
  })

export interface TracesFilter {
  dateRange: DateRange
  /** Part of the name of a span, or the id of a trace. */
  searchTerm?: string
  serviceNames?: string[]
  statusCodes?: number[]
  filterGroup?: AttributeFilter[]
  sessionId?: string
  personId?: string
  /** Only traces whose root fits, unless this is false. */
  rootSpans?: boolean
  /** Each span by itself, and not one row for each trace. */
  flatSpans?: boolean
  orderBy?: 'timestamp' | 'duration'
  orderDirection?: 'ASC' | 'DESC'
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

export interface SpansPage {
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

export const tracesQuery = (teamId: number, filter: TracesFilter, withAttributes = false) =>
  infiniteQueryOptions({
    queryKey: ['traces', teamId, 'list', filter, withAttributes],
    queryFn: ({ pageParam, signal }: { pageParam: Place; signal: AbortSignal }) =>
      post<SpansPage>(
        teamId,
        'tracing/spans/query/',
        { query: { ...filter, limit: 100, excludeAttributes: !withAttributes, ...pageParam } },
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

export const spanCountQuery = (teamId: number, filter: TracesFilter) =>
  queryOptions({
    queryKey: ['traces', teamId, 'count', filter],
    queryFn: ({ signal }) =>
      post<{ count: number; traceCount: number }>(teamId, 'tracing/spans/count/', { query: filter }, signal),
    placeholderData: keepPreviousData,
  })

export interface Heatmap {
  /** Seconds from one time to the next. */
  step: number
  from: string
  to: string
  results: { time: number; bucket_ns: number; count: number; error_count: number }[]
}

export const heatmapQuery = (teamId: number, filter: TracesFilter) =>
  queryOptions({
    queryKey: ['traces', teamId, 'heatmap', filter],
    queryFn: ({ signal }) => post<Heatmap>(teamId, 'tracing/spans/latency-heatmap/', { query: filter }, signal),
    placeholderData: keepPreviousData,
  })

export const durationsQuery = (teamId: number, filter: TracesFilter) =>
  queryOptions({
    queryKey: ['traces', teamId, 'durations', filter],
    queryFn: ({ signal }) =>
      post<{ results: { bucket_ns: number; service: string; count: number }[] }>(
        teamId,
        'tracing/spans/duration-histogram/',
        { query: filter },
        signal,
      ),
    placeholderData: keepPreviousData,
  })

export interface Operation {
  service_name: string
  name: string
  count: number
  error_count: number
  p50_duration_nano: number
  p95_duration_nano: number
  p99_duration_nano: number
  p999_duration_nano: number
  total_duration_nano: number
}
export interface OperationsAnswer {
  results: Operation[]
  seconds: number
  hasMore: boolean
}

export const operationsQuery = (teamId: number, filter: TracesFilter) =>
  queryOptions({
    queryKey: ['traces', teamId, 'operations', filter],
    queryFn: ({ signal }) =>
      post<OperationsAnswer>(teamId, 'tracing/spans/operations/', { query: { ...filter, limit: 1000 } }, signal),
    placeholderData: keepPreviousData,
  })

interface TracePage {
  results: Span[]
  hasMore: boolean
  nextOffset: number | null
}

const DAY = 86_400_000

const daysAround = (at: string | null) => {
  const time = at === null ? NaN : Date.parse(at)
  return Number.isNaN(time) ? null : { date_from: new Date(time - DAY).toISOString(), date_to: new Date(time + DAY).toISOString() }
}

/** Only the first spans of a trace, for a look at several traces together. */
export const traceStartQuery = (teamId: number, traceId: string, at: string) => {
  const dateRange = daysAround(at)
  return queryOptions({
    queryKey: ['traces', teamId, 'start', traceId.toUpperCase(), dateRange],
    queryFn: ({ signal }) => post<TracePage>(teamId, `tracing/spans/trace/${traceId}/`, { offset: 0, ...(dateRange && { dateRange }) }, signal),
  })
}

/** `at` is a time near the trace, which spares the server a search through all days. */
export const traceQuery = (teamId: number, traceId: string, at: string | null = null) => {
  const dateRange = daysAround(at)
  return infiniteQueryOptions({
    queryKey: ['traces', teamId, 'one', traceId.toUpperCase(), dateRange],
    queryFn: ({ pageParam, signal }) =>
      post<TracePage>(
        teamId,
        `tracing/spans/trace/${traceId}/`,
        { offset: pageParam, ...(dateRange && { dateRange }) },
        signal,
      ),
    initialPageParam: 0,
    getNextPageParam: (page) => page.nextOffset,
  })
}

export type Product = 'logs' | 'traces'

const suggestPath = (product: Product, what: string) => (product === 'logs' ? `logs/${what}/` : `tracing/spans/${what}/`)

const suggestQuery = (dateRange: DateRange) => ({ dateRange: JSON.stringify(dateRange) })

export const attributeNamesQuery = (
  teamId: number,
  product: Product,
  type: 'log' | 'resource',
  dateRange: DateRange,
  search: string,
  /** Only these, to see which of them are there. */
  keys: readonly string[] = [],
) =>
  queryOptions({
    queryKey: ['logs', teamId, 'names', product, type, dateRange, search, keys],
    queryFn: ({ signal }) =>
      request<{ results: { name: string; propertyFilterType: FilterType }[] }>(
        'GET',
        projectPath(teamId, suggestPath(product, 'attributes')),
        { query: { ...suggestQuery(dateRange), attribute_type: type, search, keys: keys.join(','), limit: 100 }, signal },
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

/** When an alert on logs fires. */
export interface Trigger {
  operator: 'above' | 'below'
  threshold: number
  windowMinutes: number
  /** So many of the last `periods` checks must be bad. */
  datapoints: number
  periods: number
  /** Minutes between two checks. */
  everyMinutes: number
}

type AlertFilter = Omit<LogsFilter, 'dateRange'>

/** The filter as a query that an alert can watch. */
export const alertSql = (teamId: number, filter: AlertFilter, trigger: Trigger) =>
  request<{ query: string }>('POST', projectPath(teamId, 'logs/alert_query/'), {
    body: { query: { ...filter, ...trigger } },
  })

export interface Simulation {
  points: { time: string; count: number; firing: boolean }[]
  incidents: { from: string; to: string | null; worst: number }[]
  fire_count: number
  resolve_count: number
  firing_seconds: number
}

/** What the alert would have done in the past. */
export const simulationQuery = (teamId: number, filter: AlertFilter, trigger: Trigger, from: string) =>
  queryOptions({
    queryKey: ['logs', teamId, 'simulation', filter, trigger, from],
    queryFn: ({ signal }) =>
      post<Simulation>(
        teamId,
        'logs/simulate_alert/',
        { query: { ...filter, ...trigger, dateRange: { date_from: from, date_to: null } } },
        signal,
      ),
    placeholderData: keepPreviousData,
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
  scope_path_pattern: string | null
  /** About how many it left out in the last 24 hours. */
  dropped_24h: number
}

const rulesPath = 'logs/sampling_rules/'
export const samplingRulesQuery = (teamId: number, source: SamplingRule['source']) =>
  queryOptions({
    queryKey: ['logs', teamId, 'rules', source],
    queryFn: ({ signal }) => request<Page<SamplingRule>>('GET', projectPath(teamId, rulesPath), { query: { source }, signal }),
  })
export const ruleQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['logs', teamId, 'rules', 'one', id],
    queryFn: ({ signal }) => request<SamplingRule>('GET', projectPath(teamId, `${rulesPath}${id}/`), { signal }),
  })
/** `ids` are all rules of the kind. The first that fits decides. */
export const orderRules = (teamId: number, source: SamplingRule['source'], ids: string[]) =>
  request<Page<SamplingRule>>('POST', projectPath(teamId, `${rulesPath}reorder/`), {
    query: { source },
    body: { ordered_ids: ids },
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
  created_at: string
  created_by: { id: number; first_name: string; email: string } | null
}

const viewsPath = (product: Product, rest = '') => `${product === 'logs' ? 'logs' : 'tracing'}/views/${rest}`

export const viewsQuery = (teamId: number, product: Product = 'logs') =>
  queryOptions({
    queryKey: [product, teamId, 'views'],
    queryFn: ({ signal }) => request<Page<SavedView>>('GET', projectPath(teamId, viewsPath(product)), { signal }),
  })

export const createView = (
  teamId: number,
  product: Product,
  body: { name: string; filters: Record<string, unknown>; columns: unknown[] | null },
) => request<SavedView>('POST', projectPath(teamId, viewsPath(product)), { body })

export const deleteView = (teamId: number, product: Product, id: string) =>
  request<void>('DELETE', projectPath(teamId, viewsPath(product, `${encodeURIComponent(id)}/`)))
