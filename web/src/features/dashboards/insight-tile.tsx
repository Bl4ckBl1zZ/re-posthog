import { useEffect, useMemo, useState } from 'react'

import { useIsFetching, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { RefreshCw } from 'lucide-react'
import type { ReactNode } from 'react'

import { explainQueryError, type QuerySpec, refreshQuery, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ErrorState, Skeleton } from '@/components/states'
import { TimeAgo } from '@/components/time'
import type { Actors } from '@/features/insights/actors'
import { InsightResult } from '@/features/insights/insight-result'
import { PersonsPanel } from '@/features/insights/persons-panel'

import { type InsightAnswer, type Tile, toInsightAnswer } from './api'
import { insightName } from './names'
import { TileFrame, useWasSeen } from './tile'

interface InsightTileProps {
  tile: Tile & { insight: NonNullable<Tile['insight']> }
  spec: QuerySpec
  /** Whether the stored result was made with these filters. */
  isStoredFor: boolean
  actions?: ReactNode
  movable?: boolean
}

/** An insight on a dashboard. Calculates it once it comes into sight. */
export function InsightTile({ tile, spec, isStoredFor, actions, movable = false }: InsightTileProps) {
  const { team } = useCurrentProject()
  const { ref, seen } = useWasSeen()
  const run = useQueryRun(team.id, seen ? spec : null)
  const [actors, setActors] = useState<Actors | null>(null)
  const { insight } = tile
  // The list of persons knows nothing of filters of the dashboard, and would show others than were counted.
  const stored = isStoredFor && insight.last_refresh ? insight : null
  const answer: InsightAnswer | null = run.data ? toInsightAnswer(run.data) : stored
  const name = insightName(insight)
  return (
    <div ref={ref} className="h-full">
      <TileFrame
        color={tile.color}
        movable={movable}
        description={tile.show_description ? insight.description : undefined}
        actions={actions}
        title={
          <Link
            to="/project/$teamId/insights/$shortId"
            params={{ teamId: team.id, shortId: insight.short_id }}
            className="hover:underline"
          >
            {name}
          </Link>
        }
        footer={
          <div className="flex h-7 shrink-0 items-center gap-1 px-3 text-xs text-muted">
            {run.isRunning ? (
              <>
                <span role="status">Calculating…</span>
                <Button size="sm" variant="ghost" onClick={run.cancel}>
                  Stop
                </Button>
              </>
            ) : (
              answer && (
                <>
                  <TimeAgo value={answer.last_refresh} />
                  <IconButton size="sm" label={`Refresh ${name}`} icon={<RefreshCw size={12} aria-hidden />} onClick={run.refresh} />
                </>
              )
            )}
          </div>
        }
      >
        {(height) => <TileResult answer={answer} error={run.error} isStopped={run.isCancelled} onRetry={run.refresh} insight={insight} name={name} height={height} timezone={team.timezone} {...(!spec.filtersOverride && !spec.variablesOverride && { onPick: setActors })} />}
      </TileFrame>
      <PersonsPanel teamId={team.id} actors={actors} onClose={() => setActors(null)} />
    </div>
  )
}

interface TileResultProps {
  answer: InsightAnswer | null
  error: Error | null
  isStopped?: boolean
  onRetry?: () => void
  insight: { query: InsightTileProps['tile']['insight']['query'] }
  name: string
  height: number
  timezone: string
  /** Not on shared pages: visitors must not see persons. */
  onPick?: ((actors: Actors) => void) | undefined
}

export function TileResult({ answer, error, isStopped = false, onRetry, insight, name, height, timezone, onPick }: TileResultProps) {
  const problem = error && explainQueryError(error)
  if (answer) {
    return (
      <div className="px-2 pb-1">
        {problem && <Banner tone="warning">Could not refresh: {problem.detail}</Banner>}
        <InsightResult
          query={insight.query}
          results={answer.result}
          columns={answer.columns}
          types={answer.types}
          title={name}
          // Room for the legend and the notes below the drawing.
          height={Math.max(120, height - 56)}
          timezone={timezone}
          computedAt={answer.last_refresh ?? undefined}
          toolbar={false}
          onPick={onPick}
        />
      </div>
    )
  }
  if (problem) {
    return <ErrorState title={problem.title} error={new Error(problem.detail)} {...(problem.canRetry && onRetry && { onRetry })} />
  }
  if (isStopped) return <ErrorState title="Stopped" error={new Error('The query was stopped.')} {...(onRetry && { onRetry })} />
  return (
    <div role="status" className="h-full p-3">
      <span className="sr-only">Loading {name}</span>
      <Skeleton className="h-full w-full" />
    </div>
  )
}

/** "Refresh all", by hand and every few minutes. The server runs a few at a time and lets the others wait. */
export function useRefreshAll(teamId: number, specs: readonly QuerySpec[], minutes: number | undefined) {
  const client = useQueryClient()
  const isRefreshing = useIsFetching({ queryKey: ['query', teamId] }) > 0
  const key = JSON.stringify(specs)
  const refreshAll = useMemo(() => {
    const all = JSON.parse(key) as QuerySpec[]
    return () => {
      const waiting = [...all]
      const next = async (): Promise<void> => {
        const spec = waiting.shift()
        if (!spec) return
        await refreshQuery(client, teamId, spec)
        return next()
      }
      for (let at = 0; at < 4; at++) void next()
    }
  }, [client, key, teamId])
  useEffect(() => {
    if (minutes === undefined || !(minutes >= 1)) return
    const timer = setInterval(() => {
      // A tab that nobody sees needs no new numbers.
      if (document.visibilityState !== 'hidden') refreshAll()
    }, minutes * 60_000)
    return () => clearInterval(timer)
  }, [minutes, refreshAll])
  return { refreshAll, isRefreshing }
}
