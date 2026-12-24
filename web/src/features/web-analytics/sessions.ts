import { useInfiniteQuery } from '@tanstack/react-query'

import type { MoreRows } from '@/api/pages'
import type { QueryAnswer, QueryNode } from '@/api/query'
import { environmentPath, request } from '@/api/request'

import { common, hogql } from './api'
import type { WebSearch } from './search'

export interface SessionRow {
  id: string
  start: string
  /** In seconds. */
  duration: number
  pages: number
  entry: string | null
  exit: string | null
  channel: string | null
  isBounce: boolean
  /** UUID. */
  person: string
  distinctId: string
}

type Values = [
  id: string,
  start: string,
  duration: number,
  pages: number,
  entry: string | null,
  exit: string | null,
  channel: string | null,
  isBounce: boolean | null,
  person: string,
  distinctId: string,
]

const PAGE = 100
const COLUMNS =
  'session_id, $start_timestamp, $session_duration, length($pages) AS page_count, $entry_current_url, $end_current_url, $channel_type, $is_bounce, toString($person_id), distinct_id'

/** Behind the last session of the page before, so that new sessions do not move the rest. */
export interface Cursor {
  start: string
  id: string
}

/** Sessions that began in the time of the page and have page views, the newest first. */
export function sessionsQuery(search: WebSearch, cursor: Cursor | null): QueryNode {
  const { properties, filterTestAccounts } = common(search)
  const conditions = [
    '$start_timestamp >= {filters.dateRange.from}',
    '$start_timestamp <= {filters.dateRange.to}',
    'page_count > 0',
    // One of its events meets the conditions, as everywhere in web analytics.
    ...((properties as unknown[]).length > 0 || filterTestAccounts === true
      ? ["session_id IN (SELECT $session_id FROM events WHERE event IN ('$pageview', '$screen') AND {filters})"]
      : []),
    ...(cursor ? ['($start_timestamp < {start} OR ($start_timestamp = {start} AND session_id < {id}))'] : []),
  ]
  const sql = `SELECT ${COLUMNS} FROM sessions WHERE ${conditions.join(' AND ')} ORDER BY $start_timestamp DESC, session_id DESC LIMIT ${PAGE}`
  return { ...hogql('sessions', sql, search), ...(cursor && { values: cursor }) }
}

async function fetchPage(teamId: number, search: WebSearch, cursor: Cursor | null, signal: AbortSignal): Promise<SessionRow[]> {
  const body = { query: sessionsQuery(search, cursor) }
  const { results } = await request<QueryAnswer<Values[]>>('POST', environmentPath(teamId, 'query/'), { body, signal })
  return results.map(([id, start, duration, pages, entry, exit, channel, isBounce, person, distinctId]) => ({
    ...{ id, start, duration, pages, entry, exit, channel, person, distinctId },
    isBounce: isBounce === true,
  }))
}

export function useSessions(teamId: number, search: WebSearch) {
  const { dateRange, properties, filterTestAccounts } = common(search)
  const list = useInfiniteQuery({
    queryKey: ['web-sessions', teamId, dateRange, properties, filterTestAccounts],
    queryFn: ({ pageParam, signal }) => fetchPage(teamId, search, pageParam, signal),
    initialPageParam: null as Cursor | null,
    getNextPageParam: (page): Cursor | null => {
      const last = page.at(-1)
      return last && page.length === PAGE ? { start: last.start, id: last.id } : null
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
    rows: list.data?.pages.flat(),
    error: list.isFetchNextPageError ? null : list.error,
    refetch: () => void list.refetch(),
    more,
  }
}
