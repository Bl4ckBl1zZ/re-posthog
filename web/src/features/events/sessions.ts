import { queryOptions, useInfiniteQuery } from '@tanstack/react-query'

import type { MoreRows } from '@/api/pages'
import type { PropertyFilter } from '@/components/property-filter'
import { isComplete } from '@/components/property-filter'
import type { DateRange } from '@/lib/date-range'

import { codeOf, endOf, isAggregate, runRows, toText } from './explore'

export const SESSION_DEFAULTS = ['session_id', 'distinct_id', '$start_timestamp', '$end_timestamp', '$session_duration', '$entry_current_url', '$pageview_count', '$is_bounce']

export interface SessionFilters {
  event: string | null
  action: number | null
  properties: PropertyFilter[]
  range: DateRange
  withoutTests: boolean
  /** A column, or null for the end. */
  sort: string | null
  ascending: boolean
}

export interface SessionRow {
  key: string
  /** Not there if sessions are counted together. */
  session?: { id: string; distinctId: string; start: string; end: string }
  values: unknown[]
}

const OWN = ['session_id', 'distinct_id', '$start_timestamp', '$end_timestamp']
const PAGE = 100

export function toSessionsQuery({ event, action, properties, range, withoutTests, sort, ascending }: SessionFilters, select: readonly string[]) {
  return {
    kind: 'SessionsQuery',
    select,
    ...(event !== null && { event }),
    ...(action !== null && { actionId: action }),
    properties: properties.filter(isComplete),
    after: range.date_from ?? 'all',
    ...(range.date_to !== null && { before: endOf(range.date_to) }),
    ...(withoutTests && { filterTestAccounts: true }),
    orderBy: [`${sort === null ? '$end_timestamp' : codeOf(sort)} ${ascending ? 'ASC' : 'DESC'}`],
  }
}

export function useSessions(teamId: number, filters: SessionFilters, columns: readonly string[]) {
  const isCounted = columns.some(isAggregate)
  const { orderBy, ...rest } = toSessionsQuery(filters, isCounted ? columns : [...OWN, ...columns])
  const query = { ...rest, ...((!isCounted || filters.sort !== null) && { orderBy }) }
  const list = useInfiniteQuery({
    queryKey: ['sessions', teamId, query],
    queryFn: async ({ pageParam, signal }) => {
      const start = performance.now()
      const answer = await runRows(teamId, { ...query, offset: pageParam, limit: PAGE }, signal)
      return { ...answer, seconds: (performance.now() - start) / 1000 }
    },
    initialPageParam: 0,
    getNextPageParam: ({ hasMore }, pages) => (hasMore ? pages.length * PAGE : null),
    retry: false,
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
  const all = list.data?.pages.flatMap(({ results }) => results)
  // The pages are counted, so a new session can move one into two of them.
  const seen = new Set<string>()
  const rows = all?.flatMap((row, index): SessionRow[] => {
    if (isCounted) return [{ key: String(index), values: row }]
    const [id, distinctId, start, end, ...values] = row
    const key = toText(id)
    if (seen.has(key)) return []
    seen.add(key)
    return [{ key, session: { id: key, distinctId: toText(distinctId), start: toText(start), end: toText(end) }, values }]
  })
  return {
    rows,
    query,
    more,
    seconds: list.data?.pages[0]?.seconds,
    error: list.isFetchNextPageError ? null : list.error,
    isLoading: list.isFetching && !list.isFetchingNextPage,
  }
}

const HOUR = 3_600_000
/**
 * Between which times a session was. Ids of the SDKs have their time in front, which spares the server from reading all
 * sessions. A session lasts a day at most.
 */
export function rangeOfSession(id: string): { after: string; before?: string } {
  const isTimed = /^[\da-f]{8}-[\da-f]{4}-7[\da-f]{3}-/i.test(id)
  if (!isTimed) return { after: '-90d' }
  const start = Number.parseInt(id.replaceAll('-', '').slice(0, 12), 16)
  // The clock of a phone can be wrong by some hours.
  return { after: new Date(start - 25 * HOUR).toISOString(), before: new Date(start + 49 * HOUR).toISOString() }
}

const quote = (text: string) => `'${text.replaceAll('\\', '\\\\').replaceAll("'", "\\'")}'`

export const DETAILS = [
  'distinct_id',
  '$start_timestamp',
  '$end_timestamp',
  '$session_duration',
  '$pageview_count',
  '$autocapture_count',
  '$screen_count',
  '$num_uniq_urls',
  '$urls',
  '$is_bounce',
  '$entry_current_url',
  '$entry_pathname',
  '$end_current_url',
  '$end_pathname',
  '$last_external_click_url',
  '$channel_type',
  '$entry_referring_domain',
  '$entry_utm_source',
  '$entry_utm_campaign',
  '$entry_utm_medium',
  '$entry_utm_term',
  '$entry_utm_content',
  '$entry_gclid',
  '$entry_gad_source',
  '$entry_fbclid',
] as const
export type SessionDetails = Record<(typeof DETAILS)[number], unknown>

export const sessionQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['session', teamId, id],
    queryFn: async ({ signal }) => {
      const node = { kind: 'SessionsQuery', select: DETAILS, where: [`session_id = ${quote(id)}`], ...rangeOfSession(id), limit: 1 }
      const { results } = await runRows(teamId, node, signal)
      const row = results[0]
      return row ? (Object.fromEntries(DETAILS.map((name, index) => [name, row[index]])) as SessionDetails) : null
    },
    retry: false,
    staleTime: 60_000,
  })

/** How many events a session has, which its counts by kind do not say. */
export const sessionCountQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['session', teamId, id, 'count'],
    queryFn: async ({ signal }) => {
      const node = { kind: 'EventsQuery', select: ['count()'], where: [`$session_id = ${quote(id)}`], ...rangeOfSession(id), limit: 1 }
      const { results } = await runRows(teamId, node, signal)
      return Number(results[0]?.[0] ?? 0)
    },
    retry: false,
    staleTime: 60_000,
  })

export interface SessionEvent {
  uuid: string
  timestamp: string
  name: string
  distinctId: string
  url: string | undefined
  /** Type and message of an error. */
  problem: string | undefined
  isDanger: boolean
  isWarning: boolean
}

const EVENT_COLUMNS = [
  'uuid',
  'timestamp',
  'event',
  'distinct_id',
  'coalesce(properties.$current_url, properties.$screen_name)',
  'properties.$exception_types',
  'properties.$exception_values',
  'properties.$level',
  'properties.$response_status',
]
const EVENTS = 50

const firstOf = (value: unknown) => {
  // Lists arrive as text or as they are.
  const text = toText(value)
  if (!text.startsWith('[')) return text
  try {
    return toText((JSON.parse(text) as unknown[])[0])
  } catch {
    return text
  }
}

function toSessionEvent([uuid, timestamp, event, distinctId, url, types, values, level, status]: unknown[]): SessionEvent {
  const name = toText(event)
  const isException = name === '$exception'
  return {
    uuid: toText(uuid),
    timestamp: toText(timestamp),
    name,
    distinctId: toText(distinctId),
    url: toText(url) || undefined,
    problem: isException ? [firstOf(types), firstOf(values)].filter(Boolean).join(': ') || 'Error' : undefined,
    isDanger: isException || Number(toText(status)) >= 400,
    isWarning: ['warn', 'warning'].includes(toText(level).toLowerCase()),
  }
}

export function useSessionEvents(teamId: number, id: string, newestFirst: boolean) {
  const list = useInfiniteQuery({
    queryKey: ['session', teamId, id, 'events', newestFirst],
    queryFn: ({ pageParam, signal }) => {
      const range = rangeOfSession(id)
      const node = {
        kind: 'EventsQuery',
        select: EVENT_COLUMNS,
        where: [`$session_id = ${quote(id)}`],
        ...range,
        ...(pageParam !== null && (newestFirst ? { before: pageParam } : { after: pageParam })),
        orderBy: [`timestamp ${newestFirst ? 'DESC' : 'ASC'}`],
        limit: EVENTS,
      }
      return runRows(teamId, node, signal)
    },
    initialPageParam: null as string | null,
    getNextPageParam: ({ results, hasMore }) => {
      const last = results.at(-1)
      return hasMore && last ? `${toText(last[1])}|${toText(last[0])}` : null
    },
    retry: false,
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
  return { events: list.data?.pages.flatMap(({ results }) => results.map(toSessionEvent)), more, error: list.isFetchNextPageError ? null : list.error, refetch: () => void list.refetch() }
}

/** `1h 4m 12s`. */
export function formatSeconds(value: unknown): string {
  const seconds = Math.round(Number(toText(value)))
  if (!Number.isFinite(seconds)) return '–'
  const parts = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
  const text = parts.flatMap((part, index) => (part > 0 ? [`${part}${'hms'[index] ?? ''}`] : []))
  return text.join(' ') || '0s'
}
