import { useInfiniteQuery, useQuery } from '@tanstack/react-query'

import type { MoreRows } from '@/api/pages'
import type { QueryAnswer } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { isComplete, type PropertyFilter } from '@/components/property-filter'
import { type DateRange, isAbsoluteDate } from '@/lib/date-range'

/** Columns are HogQL with a title after `--`, as PostHog stores them. */
export const DEFAULT_COLUMNS = [
  'event',
  'person_display_name -- Person',
  'coalesce(properties.$current_url, properties.$screen_name) -- URL or screen',
  'properties.$lib -- Library',
]

export const codeOf = (column: string) => (column.split('--')[0] ?? '').trim()

/** The title of a column: what is behind the dashes, or the name of the property. */
export function titleOf(column: string): string {
  const at = column.indexOf('--')
  const title = at < 0 ? '' : column.slice(at + 2).trim()
  if (title) return title
  const code = codeOf(column)
  if (code === 'event') return 'Event'
  const property = /^(?:person\.)?properties\.(?:`((?:\\.|[^`\\])*)`|([\w$]+))$/.exec(code)
  return property?.[2] ?? property?.[1]?.replace(/\\(.)/g, '$1') ?? code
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

export const DEFAULT_RANGE: DateRange = { date_from: '-24h', date_to: null }

/** The end of a day belongs to the range, but to `EventsQuery` a date is its first moment. */
const endOf = (date: string) => (isAbsoluteDate(date) && date.length === 10 ? `${date} 23:59:59.999999` : date)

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

const run = (teamId: number, query: object, signal?: AbortSignal) =>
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
  const { results, hasMore } = await run(teamId, { ...toEventsQuery(filters, [...OWN, ...columns]), limit }, signal)
  return { results: results.map(toRow), hasMore }
}

const PAGE = 100

/**
 * Events page by page. By time, a page begins behind the last event before, so that new events do not
 * move the rest. In other orders it can only count.
 */
export function useEvents(teamId: number, filters: EventFilters, columns: readonly string[]) {
  const query = toEventsQuery(filters, [...OWN, ...columns])
  const list = useInfiniteQuery({
    queryKey: ['events', teamId, query],
    queryFn: ({ pageParam, signal }) => {
      const from =
        typeof pageParam === 'number'
          ? { offset: pageParam }
          : pageParam && (filters.ascending ? { after: pageParam } : { before: pageParam })
      return run(teamId, { ...query, ...from, limit: PAGE }, signal)
    },
    initialPageParam: null as string | number | null,
    getNextPageParam: ({ results, hasMore }, pages) => {
      const last = results.at(-1)
      if (!hasMore || !last) return null
      if (filters.sort !== null) return pages.length * PAGE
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
  return {
    rows: list.data?.pages.flatMap(({ results }) => results.map(toRow)),
    error: list.isFetchNextPageError ? null : list.error,
    isLoading: list.isFetching && !list.isFetchingNextPage,
    more,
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

export function useFullEvent(teamId: number, key: EventKey | null) {
  return useQuery({
    queryKey: ['event', teamId, key?.uuid],
    queryFn: async ({ signal }) => {
      if (!key) return null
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
      const { results } = await run(teamId, query, signal)
      const [event, person] = (results[0] ?? []) as [FullEvent?, EventPerson?]
      return event ? { event, person: person?.uuid ? person : null } : null
    },
    enabled: key !== null,
    staleTime: 60_000,
    retry: false,
  })
}

/** More would not fit into an answer of the server when events are large. */
export const EXPORT_ROWS = 10_000

export async function fetchExport(teamId: number, filters: EventFilters, columns: readonly string[], signal: AbortSignal) {
  const query = { ...toEventsQuery(filters, columns), limit: EXPORT_ROWS }
  const { results, hasMore } = await run(teamId, query, signal)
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
