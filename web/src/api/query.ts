import { keepPreviousData, type QueryClient, useQuery, useQueryClient } from '@tanstack/react-query'

import { ApiError, environmentPath, request } from './request'

/** A query in PostHog's format, such as `{ kind: 'TrendsQuery', series: [...] }`. */
export interface QueryNode {
  kind: string
  [key: string]: unknown
}

export interface QuerySpec {
  query: QueryNode
  /** Filters of a dashboard, laid over those of the query. */
  filtersOverride?: Record<string, unknown> | undefined
  variablesOverride?: Record<string, unknown> | undefined
}

export interface QueryAnswer<Results = unknown> {
  /** The shape depends on the kind of query. */
  results: Results
  columns: string[] | null
  /** Name and ClickHouse type of each column. */
  types: [name: string, type: string][] | null
  hasMore: boolean
  is_cached: boolean
  /** When it was calculated. */
  last_refresh: string
  timezone: string
}

const queryKey = (teamId: number, spec: QuerySpec | null) => ['query', teamId, spec] as const

const options = <Results>(teamId: number, spec: QuerySpec | null, force = false) => ({
  queryKey: queryKey(teamId, spec),
  queryFn: ({ signal }: { signal: AbortSignal }) =>
    request<QueryAnswer<Results>>('POST', environmentPath(teamId, 'query/'), {
      body: {
        query: spec?.query,
        filters_override: spec?.filtersOverride,
        variables_override: spec?.variablesOverride,
        ...(force && { refresh: 'force_blocking' }),
      },
      signal,
    }),
  // The server has tried for up to a minute already, and a wrong query stays wrong.
  retry: false,
})

/** Runs it again on the server, also if the last result is recent. For "refresh all" of a dashboard. */
export async function refreshQuery(client: QueryClient, teamId: number, spec: QuerySpec): Promise<void> {
  await client.cancelQueries({ queryKey: queryKey(teamId, spec), exact: true })
  // An error is in the state of the query, where all who show it see it.
  await client.fetchQuery({ ...options(teamId, spec, true), staleTime: 0 }).catch(() => undefined)
}

type Settings = Record<string, unknown> | undefined
/** Queries of one kind can have results of different shapes, by how they are shown. */
function shapeOf({ kind, source, trendsFilter, funnelsFilter }: QueryNode): string {
  const inner = source as QueryNode | undefined
  const views = [(trendsFilter as Settings)?.display, (funnelsFilter as Settings)?.funnelVizType]
  return JSON.stringify([kind, ...views, inner?.kind ? shapeOf(inner) : null])
}

export interface QueryRun<Results = unknown> {
  data: QueryAnswer<Results> | undefined
  error: Error | null
  isRunning: boolean
  /** `data` belongs to the query before this one. Show it as old. */
  isOutdated: boolean
  /** Someone has stopped it before there was a result. */
  isCancelled: boolean
  /** Stops it on the server too. What was there before stays. */
  cancel: () => void
  /** Runs it again, past the results that the server has kept. */
  refresh: () => void
}

/**
 * Runs a query and keeps its result. When the query changes, the one before is stopped, and its
 * result stays until the new one arrives. `null` runs nothing, for a query that is not finished.
 */
export function useQueryRun<Results = unknown>(teamId: number, spec: QuerySpec | null): QueryRun<Results> {
  const client = useQueryClient()
  const { data, error, fetchStatus, isPlaceholderData, isPending } = useQuery({
    ...options<Results>(teamId, spec),
    enabled: spec !== null,
    // As long as the server keeps a result.
    staleTime: 60_000,
    // Queries are expensive. People ask for new numbers with a button.
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
    placeholderData: (previous, before) => {
      const [, team, last] = (before?.queryKey ?? []) as unknown as Partial<ReturnType<typeof queryKey>>
      // Other views need other results, and nothing may be shown in the wrong project.
      const fits = spec !== null && team === teamId && last !== undefined && last !== null && shapeOf(last.query) === shapeOf(spec.query)
      return fits ? keepPreviousData(previous) : undefined
    },
  })
  const isRunning = fetchStatus !== 'idle'
  return {
    data,
    error,
    isRunning,
    isOutdated: isPlaceholderData,
    isCancelled: spec !== null && !isRunning && !error && (isPending || isPlaceholderData),
    cancel: () => void client.cancelQueries({ queryKey: queryKey(teamId, spec), exact: true }),
    refresh: () => {
      if (spec) void refreshQuery(client, teamId, spec)
    },
  }
}

/** What went wrong with a query, and whether the same query may work later. */
export function explainQueryError(error: Error): { title: string; detail: string; canRetry: boolean } {
  const { message: detail } = error
  if (!(error instanceof ApiError)) return { title: 'This could not be shown', detail, canRetry: true }
  if (error.code === 'query_limit') {
    return { title: 'This query is too large', detail: `${detail} Try a shorter time range or more filters.`, canRetry: true }
  }
  if (error.status === 400) return { title: 'This query has a mistake', detail, canRetry: false }
  if (error.status === 403) return { title: 'You may not see this', detail, canRetry: false }
  if (error.status === 429 || error.status === 503) return { title: 'The server is busy', detail, canRetry: true }
  return { title: 'The query failed', detail, canRetry: true }
}
