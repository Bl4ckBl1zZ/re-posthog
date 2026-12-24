import { searchJson, searchOneOf, searchText } from '@/lib/search'

import { type AttributeFilter, type GroupKey, type Level, LEVELS, type LogsFilter, type TracesFilter } from './api'
import { DEFAULT_RANGE } from './time-range'

/** What the addresses of the pages for logs and traces hold. */

const isTexts = (value: unknown): value is string[] =>
  Array.isArray(value) && value.every((item) => typeof item === 'string')
const isLevels = (value: unknown): value is Level[] =>
  isTexts(value) && value.every((item) => (LEVELS as readonly string[]).includes(item))
const isFilters = (value: unknown): value is AttributeFilter[] =>
  Array.isArray(value) &&
  value.every(
    (item: unknown) =>
      typeof item === 'object' && item !== null && 'key' in item && 'type' in item && typeof item.key === 'string',
  )
const isGroups = (value: unknown): value is GroupKey[] =>
  Array.isArray(value) &&
  value.every(
    (item: unknown) =>
      typeof item === 'object' &&
      item !== null &&
      'key' in item &&
      typeof item.key === 'string' &&
      'type' in item &&
      ['log', 'log_attribute', 'log_resource_attribute'].includes(String(item.type)),
  )

/** What both pages have in their address. */
interface SharedSearch {
  from?: string | undefined
  to?: string | undefined
  /** In messages, or in names of spans. */
  q?: string | undefined
  services?: string[] | undefined
  filters?: AttributeFilter[] | undefined
  session?: string | undefined
  person?: string | undefined
  /** Short id of the saved view that was opened. */
  saved?: string | undefined
  /** An old address had filters that this page cannot show. */
  lost?: boolean | undefined
}

export interface LogsSearch extends SharedSearch {
  levels?: Level[] | undefined
  order?: 'earliest' | undefined
  /** Columns that a link brings. They are added to those of the browser. */
  columns?: string[] | undefined
  show?: 'patterns' | 'group' | undefined
  groups?: GroupKey[] | undefined
  compare?: 'previous' | 'week' | undefined
  /** The log that is open. */
  open?: string | undefined
  /** Its time, so that it is also found when the list is somewhere else. */
  at?: string | undefined
}

export const COMPARISONS = ['previous', 'day', 'week'] as const
export type Comparison = (typeof COMPARISONS)[number]

export interface TracesSearch extends SharedSearch {
  show?: 'traces' | 'operations' | undefined
  chart?: 'heatmap' | undefined
  order?: 'duration' | undefined
  ascending?: boolean | undefined
  errors?: boolean | undefined
  compare?: Comparison | undefined
  /** The trace that is open over the list, its span, and a time near it. */
  trace?: string | undefined
  span?: string | undefined
  ts?: string | undefined
}

type Raw = Record<string, unknown>

// Not a flag that can be off: then the address does not have it.
const isTrue = (value: unknown) => value === true || value === 'true' || undefined

const shared = (search: Raw): SharedSearch => ({
  from: searchText(search.from),
  to: searchText(search.to),
  q: searchText(search.q),
  services: searchJson(search.services, isTexts),
  filters: searchJson(search.filters, isFilters),
  session: searchText(search.session),
  person: searchText(search.person),
  saved: searchText(search.saved),
  lost: isTrue(search.lost),
})

export const readLogsSearch = (search: Raw): LogsSearch => ({
  ...shared(search),
  levels: searchJson(search.levels, isLevels),
  order: searchOneOf(search.order, ['earliest']),
  columns: searchJson(search.columns, isTexts),
  show: searchOneOf(search.show, ['patterns', 'group']),
  groups: searchJson(search.groups, isGroups),
  compare: searchOneOf(search.compare, ['previous', 'week']),
  open: searchText(search.open),
  at: searchText(search.at),
})

export const readTracesSearch = (search: Raw): TracesSearch => ({
  ...shared(search),
  show: searchOneOf(search.show, ['traces', 'operations']),
  chart: searchOneOf(search.chart, ['heatmap']),
  order: searchOneOf(search.order, ['duration']),
  ascending: isTrue(search.ascending),
  errors: isTrue(search.errors),
  compare: searchOneOf(search.compare, COMPARISONS),
  trace: searchText(search.trace),
  span: searchText(search.span),
  ts: searchText(search.ts),
})

export interface OperationSearch {
  service?: string | undefined
  name?: string | undefined
  from?: string | undefined
  to?: string | undefined
  chart?: 'heatmap' | undefined
  /** The durations that were chosen, in nanoseconds. */
  min?: string | undefined
  max?: string | undefined
  /** Of links of PostHog, see below. */
  dateRange?: undefined
}

export const readOperationSearch = (search: Raw): OperationSearch => {
  // PostHog has both dates in one.
  const old = search.dateRange as { date_from?: unknown; date_to?: unknown } | null | undefined
  return {
    service: searchText(search.service),
    name: searchText(search.name),
    from: searchText(search.from) ?? searchText(old?.date_from),
    to: searchText(search.to) ?? searchText(old?.date_to),
    // It would stay in the address, and come back when the others go.
    dateRange: undefined,
    chart: searchOneOf(search.chart, ['heatmap']),
    min: searchText(search.min),
    max: searchText(search.max),
  }
}

export const rangeOf = ({ from, to }: { from?: string | undefined; to?: string | undefined }) => ({
  date_from: from ?? (to === undefined ? DEFAULT_RANGE.date_from : null),
  date_to: to ?? null,
})

export const toLogsFilter = (search: LogsSearch): LogsFilter => ({
  dateRange: rangeOf(search),
  ...(search.q && { searchTerm: search.q }),
  ...(search.levels?.length && { severityLevels: search.levels }),
  ...(search.services?.length && { serviceNames: search.services }),
  ...(search.filters?.length && { filterGroup: search.filters }),
  ...(search.session && { sessionId: search.session }),
  ...(search.person && { personId: search.person }),
})

export const toTracesFilter = (search: TracesSearch): TracesFilter => ({
  dateRange: rangeOf(search),
  ...(search.q && { searchTerm: search.q }),
  ...(search.errors && { statusCodes: [2] }),
  ...(search.services?.length && { serviceNames: search.services }),
  ...(search.filters?.length && { filterGroup: search.filters }),
  ...(search.session && { sessionId: search.session }),
  ...(search.person && { personId: search.person }),
})
