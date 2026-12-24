import { useQuery } from '@tanstack/react-query'
import { useEffect, useMemo, useState, useSyncExternalStore } from 'react'

import { followStream, type StreamStatus } from '@/api/event-stream'
import type { QueryAnswer } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { type LiveEvent, liveEventsPath, parseLiveEvent } from '@/features/events/api'
import { environmentQuery } from '@/features/settings/api'

import { conditionsOf, hogql } from './api'
import { pathCleaner } from './clean-path'
import { liveTest } from './live-filters'
import { inWindow, LIVE_COLUMNS, type LiveRow, type LiveSummary, type LiveView, summarise, viewOfEvent, viewOfRow, WINDOW } from './live-window'
import type { WebSearch } from './search'

/** Busy sites send hundreds a second. The page changes at most this often. */
const FLUSH_MS = 1000
/** More page views than this in half an hour are not counted one by one. */
const MOST_VIEWS = 20_000
const MOST_EVENTS = 50
/** Without a stream the server is asked this often, and with one to fill what it missed. */
const POLL_MS = 30_000
const REPAIR_MS = 300_000

const VIEWS = `SELECT ${LIVE_COLUMNS} FROM events
WHERE event IN ('$pageview', '$screen') AND timestamp > now() - INTERVAL ${WINDOW} MINUTE AND timestamp <= now() AND {filters}
ORDER BY timestamp DESC LIMIT ${MOST_VIEWS}`

const subscribe = (listener: () => void) => {
  document.addEventListener('visibilitychange', listener)
  return () => document.removeEventListener('visibilitychange', listener)
}
const isVisible = () => document.visibilityState !== 'hidden'

interface Streamed {
  /** What they were filtered by. Those of other filters do not count. */
  key: string
  views: LiveView[]
  events: LiveEvent[]
}
const NOTHING: Streamed = { key: '', views: [], events: [] }

export interface LiveViews {
  /** Missing until the first answer. */
  summary: LiveSummary | undefined
  /** The newest first. */
  events: LiveEvent[]
  /** Null if the filters are only known to the server, so there is no stream. */
  status: StreamStatus | null
  error: Error | null
  isRunning: boolean
  refresh: () => void
}

/** Page views of the last half hour: those that are stored, and each new one as it arrives. Rests in a tab that nobody sees. */
export function useLiveViews(search: WebSearch): LiveViews {
  const { team } = useCurrentProject()
  const settings = useQuery(environmentQuery(team.id))
  const testFilters = settings.data?.test_account_filters
  const rules = settings.data?.path_cleaning_filters
  const properties = conditionsOf(search)
  const external = search.external ?? false
  const key = JSON.stringify([team.id, properties, external])
  const cleaner = useMemo(() => pathCleaner(rules ?? []), [rules])
  const clean = useMemo(() => (search.clean === false ? (path: string) => path : cleaner), [search.clean, cleaner])

  const test = useMemo(() => {
    // The rules for paths are in the settings. Without waiting for them the stream would start twice.
    if (settings.isPending) return undefined
    const [, own] = JSON.parse(key) as [number, ReturnType<typeof conditionsOf>, boolean]
    if (external && !testFilters) return null
    return liveTest([...own, ...(external ? (testFilters ?? []) : [])], cleaner)
  }, [key, external, testFilters, cleaner, settings.isPending])
  const canStream = test !== null

  const stored = useQuery({
    queryKey: ['web-live', team.id, 'views', properties, external],
    queryFn: async ({ signal }) => {
      const query = hogql('live views', VIEWS, search, { date_from: '-1h', date_to: null })
      const answer = await request<QueryAnswer<LiveRow[]>>('POST', environmentPath(team.id, 'query/'), { body: { query, refresh: 'force_blocking' }, signal })
      return answer.results.map(viewOfRow)
    },
    refetchInterval: canStream ? REPAIR_MS : POLL_MS,
    // Nothing came in while the tab was hidden.
    refetchOnWindowFocus: 'always',
    retry: false,
  })

  const [streamed, setStreamed] = useState(NOTHING)
  const [status, setStatus] = useState<StreamStatus>('connecting')
  const [streamError, setStreamError] = useState<Error | null>(null)
  const visible = useSyncExternalStore(subscribe, isVisible)
  useEffect(() => {
    if (!visible || !test) return
    const controller = new AbortController()
    let waiting: LiveEvent[] = []
    const flush = setInterval(() => {
      if (waiting.length === 0) return
      const fresh = waiting
      waiting = []
      setStreamed((before) => {
        const { views, events } = before.key === key ? before : NOTHING
        const known = new Set(events.map(({ uuid }) => uuid))
        // After a new connection some come a second time.
        const listed = fresh.filter(({ uuid }) => !known.has(uuid) && known.add(uuid) !== undefined).toReversed()
        return {
          key,
          views: inWindow([...views, ...fresh.flatMap((event) => viewOfEvent(event) ?? [])], Date.now()),
          events: [...listed, ...events].slice(0, MOST_EVENTS),
        }
      })
    }, FLUSH_MS)
    void followStream(
      liveEventsPath(team.id),
      { signal: controller.signal },
      {
        onMessage: (data) => {
          const event = parseLiveEvent(data)
          if (event && test(event.properties)) waiting.push(event)
        },
        onStatus: (next, error) => {
          setStatus(next)
          setStreamError(error ?? null)
        },
      },
    )
    return () => {
      controller.abort()
      clearInterval(flush)
    }
  }, [team.id, key, visible, test])

  // Old ones also go when nothing new comes.
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 5000)
    return () => clearInterval(timer)
  }, [])

  const { data } = stored
  const summary = useMemo(() => {
    if (!data) return undefined
    const fresh = streamed.key === key ? streamed.views : []
    // The clock of the page only ticks now and then, and what has just come in is newer.
    const latest = fresh.reduce((time, view) => Math.max(time, view.time), now)
    const at = Math.min(latest, now + 5000)
    return summarise(inWindow([...data, ...fresh], at), at, clean)
  }, [data, streamed, key, now, clean])

  return {
    summary,
    events: streamed.key === key ? streamed.events : [],
    status: canStream ? status : null,
    error: stored.error ?? (canStream && status === 'failed' ? streamError : null),
    isRunning: stored.isFetching,
    refresh: () => void stored.refetch(),
  }
}
