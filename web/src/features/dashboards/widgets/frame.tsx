import { type QueryClient, queryOptions, useQuery, useQueryClient } from '@tanstack/react-query'
import { RefreshCw } from 'lucide-react'
import type { ReactNode } from 'react'

import { explainQueryError } from '@/api/query'
import { ApiError, environmentPath, request } from '@/api/request'
import { IconButton } from '@/components/button'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { TimeAgo } from '@/components/time'

import type { TileFrameProps } from '../tile'
import { TileFrame, useWasSeen } from '../tile'
import { widgetsKey } from './key'
import type { TestUsers } from './settings'

export interface WidgetProps {
  /** PostHog's name of it. */
  kind: string
  teamId: number
  name: string
  /** As they are stored. */
  settings: unknown
  frame: Omit<TileFrameProps, 'children' | 'footer'>
}

/** Something that trying again does not change. */
export class WidgetProblem extends Error {
  constructor(
    readonly title: string,
    message: string,
  ) {
    super(message)
  }
}

export function checkKnown(unknown: readonly string[], what = 'This widget') {
  if (unknown.length === 0) return
  throw new WidgetProblem(
    'These settings are not supported',
    `${what} uses ${unknown.join(', ')}, which this server cannot apply. Nothing is shown, since it would be wrong. The settings are kept.`,
  )
}

/** Things that were deleted since, in the words of the widget. */
export const orGone =
  (title: string) =>
  (error: unknown): never => {
    if (error instanceof ApiError && error.status === 404) throw new WidgetProblem(title, 'It was deleted, or it never was in this project.')
    throw error
  }

const testUsersQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['environment', teamId, 'test-users'],
    queryFn: async ({ signal }) => {
      const { settings } = await request<{ settings?: Record<string, unknown> }>('GET', environmentPath(teamId), { signal })
      return settings?.test_account_filters_default_checked === true
    },
    staleTime: 5 * 60_000,
  })

/** Whether to leave out internal and test users: what the widget says, or the usual of the project. */
export const leavesOutTests = async (client: QueryClient, teamId: number, own: TestUsers): Promise<boolean> =>
  own ?? client.fetchQuery(testUsersQuery(teamId))

interface WidgetFrameProps<Data> extends WidgetProps {
  /** Gets the data. Runs once the tile is in sight, for each widget by itself. */
  load: (client: QueryClient, signal: AbortSignal) => Promise<Data>
  /** The page with all of it. A function if it needs what was found. */
  more: ReactNode | ((data: Data) => ReactNode)
  children: (data: Data) => ReactNode
}

/** A tile with a list: its loading, its faults and its age. One that is slow or fails leaves the others alone. */
export function WidgetFrame<Data>({ kind, teamId, name, settings, frame, load, more, children }: WidgetFrameProps<Data>) {
  const client = useQueryClient()
  const { ref, seen } = useWasSeen()
  const widget = useQuery({
    queryKey: [...widgetsKey(teamId), kind, settings],
    queryFn: ({ signal }) => load(client, signal),
    enabled: seen,
    retry: false,
    staleTime: 60_000,
    refetchOnWindowFocus: false,
  })
  const { data, error, isFetching } = widget
  return (
    <div ref={ref} className="h-full">
      <TileFrame
        {...frame}
        footer={
          <div className="flex h-8 shrink-0 items-center gap-1 px-3 text-xs text-muted">
            {isFetching ? (
              <span role="status">Loading…</span>
            ) : (
              <>
                {data !== undefined && <TimeAgo value={new Date(widget.dataUpdatedAt).toISOString()} />}
                {!(error instanceof WidgetProblem) && (
                  <IconButton size="sm" label={`Refresh ${name}`} icon={<RefreshCw size={12} aria-hidden />} onClick={() => void widget.refetch()} />
                )}
              </>
            )}
            <span className="ml-auto">{typeof more !== 'function' ? more : data !== undefined && more(data)}</span>
          </div>
        }
      >
        {() =>
          error ? (
            <Problem error={error} onRetry={() => void widget.refetch()} />
          ) : data === undefined ? (
            <div className="h-full p-3">
              <Skeleton className="h-full w-full" />
            </div>
          ) : (
            children(data)
          )
        }
      </TileFrame>
    </div>
  )
}

function Problem({ error, onRetry }: { error: Error; onRetry: () => void }) {
  if (error instanceof WidgetProblem) return <EmptyState title={error.title}>{error.message}</EmptyState>
  const { title, detail, canRetry } = explainQueryError(error)
  return <ErrorState title={title} error={new Error(detail)} {...(canRetry && { onRetry })} />
}
