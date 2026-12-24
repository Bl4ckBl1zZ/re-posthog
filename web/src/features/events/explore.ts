import { queryOptions, useInfiniteQuery, useQuery } from '@tanstack/react-query'

import type { MoreRows } from '@/api/pages'
import type { QueryAnswer } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { isComplete, type PropertyFilter } from '@/components/property-filter'
import { type DateRange, isAbsoluteDate } from '@/lib/date-range'
import { propertyLabel } from '@/lib/labels'

/** Columns are HogQL with a title after `--`, as PostHog stores them. */
export const DEFAULT_COLUMNS = [
  'event',
  'person_display_name -- Person',
  'coalesce(properties.$current_url, properties.$screen_name) -- URL / Screen',
  'properties.$lib',
  'timestamp',
]

/** Calculates over several events, so a row is not one event any more. */
export const isAggregate = (column: string) =>
  /\b(?:count|uniq|sum|avg|min|max|any|median|quantile|quantiles|stddev|topK|group)(?:[A-Z]\w*|If|Distinct)?\s*\(|\barg(?:Min|Max)\s*\(/.test(codeOf(column))

export const codeOf = (column: string) => (column.split('--')[0] ?? '').trim()

/** The title of a column: what is behind the dashes, or the name of the property. */
export function titleOf(column: string): string {
  const at = column.indexOf('--')
  const title = at < 0 ? '' : column.slice(at + 2).trim()
  if (title) return title
  const code = codeOf(column)
  const property = propertyIn(code)
  return TITLES[code] ?? (property ? propertyLabel(property.key, property.kind) : code)
}

const TITLES: Record<string, string> = {
  event: 'Event',
  timestamp: 'Time',
  created_at: 'First seen',
  id: 'ID',
  key: 'Key',
  uuid: 'UUID',
  person_display_name: 'Person',
  distinct_id: 'Distinct ID',
  person_id: 'Person ID',
  $session_id: 'Session ID',
  'count()': 'Count',
}

/** The property that a column shows as it is, without any calculation. */
export function propertyIn(code: string): { kind: 'event' | 'person' | 'session'; key: string } | null {
  const found = /^(person\.)?properties\.(?:`((?:\\.|[^`\\])*)`|([\w$]+))$/.exec(code)
  if (found) return { kind: found[1] ? 'person' : 'event', key: found[3] ?? found[2]?.replace(/\\(.)/g, '$1') ?? '' }
  const session = /^session\.([\w$]+)$/.exec(code)
  return session ? { kind: 'session', key: session[1] ?? '' } : null
}

export interface EventFilters {
  event: string | null
  action: number | null
  properties: PropertyFilter[]
  range: DateRange
  withoutTests: boolean
  /** A column, or null for the time. */
  sort: string | null
  ascending: boolean
}

export const DEFAULT_RANGE: DateRange = { date_from: '-1h', date_to: null }

/** Offered one after the other while nothing is found. */
export const LONGER = [
  { date_from: '-24h', label: 'Show last 24 hours' },
  { date_from: '-7d', label: 'Show last 7 days' },
  { date_from: '-30d', label: 'Show last 30 days' },
] as const

/** The next longer range, or none if an end is set or the range is long enough already. */
export function longerThan({ date_from, date_to }: DateRange) {
  if (date_to !== null) return undefined
  const hours: Record<string, number> = { M: 0, h: 1, d: 24, w: 168, m: 720, q: 2160, y: 8760 }
  const [, count, unit = ''] = /^-(\d+)([Mhdwmqy])$/.exec(date_from ?? '') ?? []
  const now = date_from === 'dStart' ? 1 : count === undefined ? undefined : Number(count) * (hours[unit] ?? 0)
  return now === undefined ? undefined : LONGER.find((_, index) => [24, 168, 720][index]! > now)
}

/** The end of a day belongs to the range, but to `EventsQuery` a date is its first moment. */
export const endOf = (date: string) => (isAbsoluteDate(date) && date.length === 10 ? `${date} 23:59:59.999999` : date)

export function toEventsQuery(filters: EventFilters, select: readonly string[]) {
  const { event, action, properties, range, withoutTests, sort, ascending } = filters
  const by = sort === null ? 'timestamp' : codeOf(sort)
  return {
    kind: 'EventsQuery',
    select,
    ...(event !== null && { event }),
    ...(action !== null && { actionId: action }),
    properties: properties.filter(isComplete),
    after: range.date_from ?? 'all',
    ...(range.date_to !== null && { before: endOf(range.date_to) }),
    ...(withoutTests && { filterTestAccounts: true }),
    orderBy: [`${by} ${ascending ? 'ASC' : 'DESC'}`],
  }
}

export const runRows = (teamId: number, query: object, signal?: AbortSignal) =>
  request<QueryAnswer<unknown[][]>>('POST', environmentPath(teamId, 'query/'), {
    body: { query },
    ...(signal && { signal }),
  })

export interface EventRow {
  uuid: string
  timestamp: string
  event: string
  /** One for each chosen column. */
  values: unknown[]
}

/** In front of the chosen columns, to find an event again. */
const OWN = ['uuid', 'timestamp', 'event']
const toRow = ([uuid, timestamp, event, ...values]: unknown[]): EventRow => ({
  uuid: String(uuid),
  timestamp: String(timestamp),
  event: String(event),
  values,
})

/** The newest events, as many as a small list has room for. */
export async function fetchNewest(teamId: number, filters: EventFilters, columns: readonly string[], limit: number, signal: AbortSignal) {
  const { results, hasMore } = await runRows(teamId, { ...toEventsQuery(filters, [...OWN, ...columns]), limit }, signal)
  return { results: results.map(toRow), hasMore }
}

/** What the links of a row need, in front of its columns. */
const LINKS = [
  'distinct_id',
  'properties.$session_id',
  'properties.$exception_issue_id',
  'properties.$ai_trace_id',
  'properties.$event_type',
  'elements_chain',
]

/** One line of the explorer. Without `event`, it stands for many events that were counted together. */
export interface GridRow {
  /** Unique in the list. */
  key: string
  values: unknown[]
  event?: {
    uuid: string
    timestamp: string
    name: string
    distinctId: string
    sessionId?: string | undefined
    issueId?: string | undefined
    traceId?: string | undefined
    /** What was clicked, for `$autocapture`. */
    element?: string | undefined
  }
}

const textOf = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)

function toGridRow(row: unknown[]): GridRow {
  const { uuid, timestamp, event: name, values } = toRow(row)
  const [distinctId, session, issue, trace, type, chain] = values
  return {
    key: uuid,
    values: values.slice(LINKS.length),
    event: {
      uuid,
      timestamp,
      name,
      distinctId: toText(distinctId),
      sessionId: textOf(session),
      issueId: textOf(issue),
      traceId: textOf(trace),
      element: name === '$autocapture' ? describeElement(textOf(type), textOf(chain)) : undefined,
    },
  }
}

const VERBS: Record<string, string> = { click: 'clicked', change: 'typed something into', submit: 'submitted', touch: 'pressed', rageclick: 'clicked' }
const NOUNS: Record<string, string> = { a: 'link', img: 'image', select: 'list' }

/** `clicked button with text "Save"`, from the elements that autocapture stores with the event. */
export function describeElement(type = 'click', chain = ''): string | undefined {
  const [first = ''] = chain.split(/;(?=[a-z][\w-]*(?:[.:]|$))/)
  const tag = /^[\w-]+/.exec(first)?.[0]
  if (tag === undefined) return undefined
  const read = (name: string) => new RegExp(`(?:^|[:"])${name}="((?:\\\\.|[^"\\\\])*)"`).exec(first)?.[1]?.replace(/\\(.)/g, '$1')
  const text = read('text') || read('attr__aria-label') || read('attr__name')
  return `${VERBS[type] ?? 'interacted with'} ${NOUNS[tag] ?? tag}${text ? ` with text "${text}"` : ''}`
}

const PAGE = 100

/** Fields of an `EventsQuery` that always count, such as `personId`. */
export type Scope = Record<string, unknown>

/**
 * Events page by page. By time, a page begins behind the last event before, so that new events do not
 * move the rest. In other orders it can only count.
 */
export function useEvents(teamId: number, filters: EventFilters, columns: readonly string[], scope: Scope = {}) {
  const isCounted = columns.some(isAggregate)
  // Without a column for the time, there is nothing to sort groups of events by.
  const canSort = !isCounted || filters.sort !== null || columns.some((column) => codeOf(column) === 'timestamp')
  const { orderBy, ...rest } = toEventsQuery(filters, isCounted ? columns : [...OWN, ...LINKS, ...columns])
  const query = { ...rest, ...(canSort && { orderBy }), ...scope }
  const list = useInfiniteQuery({
    queryKey: ['events', teamId, query],
    queryFn: async ({ pageParam, signal }) => {
      const from =
        typeof pageParam === 'number'
          ? { offset: pageParam }
          : pageParam && (filters.ascending ? { after: pageParam } : { before: pageParam })
      const start = performance.now()
      const answer = await runRows(teamId, { ...query, ...from, limit: PAGE }, signal)
      return { ...answer, seconds: (performance.now() - start) / 1000 }
    },
    initialPageParam: null as string | number | null,
    getNextPageParam: ({ results, hasMore }, pages) => {
      const last = results.at(-1)
      if (!hasMore || !last) return null
      if (filters.sort !== null || isCounted) return pages.length * PAGE
      const { uuid, timestamp } = toRow(last)
      return `${timestamp}|${uuid}`
    },
    retry: false,
    // Going through all pages again is expensive, and moves what someone reads.
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    staleTime: 60_000,
  })
  const more: MoreRows = {
    hasMore: list.hasNextPage,
    isLoading: list.isFetchingNextPage,
    error: list.isFetchNextPageError ? list.error : null,
    load: () => void list.fetchNextPage(),
  }
  const rows = list.data?.pages.flatMap(({ results }) =>
    results.map((row) => (isCounted ? { key: '', values: row } : toGridRow(row))),
  )
  return {
    rows: isCounted ? rows?.map((row, index) => ({ ...row, key: String(index) })) : rows,
    error: list.isFetchNextPageError ? null : list.error,
    isLoading: list.isFetching && !list.isFetchingNextPage,
    more,
    /** Of the first page. */
    seconds: list.data?.pages[0]?.seconds,
    query,
  }
}

export interface FullEvent {
  uuid: string
  event: string
  timestamp: string
  created_at: string
  distinct_id: string
  elements_chain: string
  properties: Record<string, unknown>
}
export interface EventPerson {
  /** Null for events without a person. */
  uuid: string | null
  properties: Record<string, unknown>
  created_at: string | null
}

/** Finds an event by its id. Its time spares the server from looking through all events. */
export interface EventKey {
  uuid: string
  timestamp: string
}
export const toKey = ({ uuid, timestamp }: EventKey) => `${timestamp}|${uuid}`
export function parseKey(key: string | undefined): EventKey | null {
  const [timestamp = '', uuid = ''] = key?.split('|') ?? []
  return /^[\da-f-]{36}$/i.test(uuid) && !Number.isNaN(Date.parse(timestamp)) ? { uuid, timestamp } : null
}

export const useFullEvent = (teamId: number, key: EventKey | null) =>
  useQuery({ ...fullEventQuery(teamId, key ?? { uuid: '', timestamp: '' }), enabled: key !== null })

export const fullEventQuery = (teamId: number, key: EventKey) =>
  queryOptions({
    queryKey: ['event', teamId, key.uuid],
    queryFn: async ({ signal }) => {
      const at = Date.parse(key.timestamp)
      const near = (milliseconds: number) => new Date(at + milliseconds).toISOString()
      const query = {
        kind: 'EventsQuery',
        select: ['*', 'person'],
        where: [`uuid = '${key.uuid}'`],
        after: near(-1000),
        before: near(1000),
        limit: 1,
      }
      const { results } = await runRows(teamId, query, signal)
      const [event, person] = (results[0] ?? []) as [FullEvent?, EventPerson?]
      return event ? { event, person: person?.uuid ? person : null } : null
    },
    staleTime: 60_000,
    retry: false,
  })

/** More would not fit into an answer of the server when events are large. */
export const EXPORT_ROWS = 10_000

/** The rows of a query again, with other columns and as many as there is room for. */
export async function fetchExport(teamId: number, query: object, columns: readonly string[], signal: AbortSignal) {
  const { results, hasMore } = await runRows(teamId, { ...query, select: columns, limit: EXPORT_ROWS }, signal)
  return { rows: results, hasMore }
}

/** Text for a cell. */
export function toText(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (typeof value === 'object') {
    // Of `person_display_name`.
    const { display_name: name } = value as { display_name?: unknown }
    return typeof name === 'string' ? name : JSON.stringify(value)
  }
  return typeof value === 'string' ? value : JSON.stringify(value)
}
