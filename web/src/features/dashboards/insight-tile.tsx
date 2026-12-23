import { useEffect, useMemo } from 'react'

import { useIsFetching, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { RefreshCw } from 'lucide-react'
import type { ReactNode } from 'react'

import { describeRun, explainQueryError, type QuerySpec, refreshQuery, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ErrorState, Skeleton } from '@/components/states'
import { TimeAgo } from '@/components/time'
import type { Annotation, GoalLine } from '@/charts'
import { useAlertLines } from '@/features/alerts/lines'
import { useNotes } from '@/features/annotations/on-charts'
import type { Actors } from '@/features/insights/actors'
import { InsightResult } from '@/features/insights/insight-result'
import { useKeptActors } from '@/features/insights/kept-actors'
import { LossMark } from '@/features/insights/loss'
import { PersonsPanel } from '@/features/insights/persons-panel'

import { type InsightAnswer, type Tile, toInsightAnswer } from './api'
import { drawnQuery, insightName } from './names'
import { TileFrame, useWasSeen } from './tile'
import { widgetsKey } from './widgets/key'

interface InsightTileProps {
  tile: Tile & { insight: NonNullable<Tile['insight']> }
  spec: QuerySpec
  dashboardId: number
  /** Whether the stored result was made with these filters. */
  isStoredFor: boolean
  actions?: ReactNode
  movable?: boolean
}

/** An insight on a dashboard. Calculates it once it comes into sight. */
export function InsightTile({ tile, spec, dashboardId, isStoredFor, actions, movable = false }: InsightTileProps) {
  const { team } = useCurrentProject()
  const { ref, seen } = useWasSeen()
  const run = useQueryRun(team.id, seen ? spec : null)
  const [actors, setActors] = useKeptActors(`tile ${tile.id}`)
  const { insight } = tile
  const query = drawnQuery(insight.query, spec.filtersOverride)
  const lines = useAlertLines(team.id, seen ? { id: insight.id, query } : null)
  const notes = useNotes(team.id, seen ? query : null, { insight: insight.id, dashboards: [dashboardId] })
  const stored = isStoredFor && insight.last_refresh ? insight : null
  const answer: InsightAnswer | null = run.data ? toInsightAnswer(run.data) : stored
  const name = insightName(insight)
  const { query: _, ...overrides } = spec
  return (
    <div ref={ref} className="h-full">
      <TileFrame
        color={tile.color}
        badge={tile.badge}
        movable={movable}
        description={tile.show_description ? insight.description : undefined}
        actions={actions}
        title={
          <Link
            to="/project/$teamId/insights/$shortId"
            params={{ teamId: team.id, shortId: insight.short_id }}
            // Or the page would show other numbers than this tile.
            search={overrides.filtersOverride || overrides.variablesOverride ? { dashboard: overrides } : {}}
            className="hover:underline"
          >
            {name}
          </Link>
        }
        footer={
          <div className="flex h-7 shrink-0 items-center gap-1 px-3 text-xs text-muted">
            <LossMark loss={insight.import_loss} />
            {run.isRunning ? (
              <>
                <span role="status">{describeRun(run)}</span>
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
        {(height) => <TileResult answer={answer} error={run.error} isStopped={run.isCancelled} onRetry={run.refresh} insight={{ query }} lines={lines} notes={notes} name={name} height={height} timezone={team.timezone} onPick={setActors} />}
      </TileFrame>
      <PersonsPanel teamId={team.id} actors={actors} onClose={() => setActors(null)} overrides={overrides} />
    </div>
  )
}

const NO_LINES: GoalLine[] = []

interface TileResultProps {
  answer: InsightAnswer | null
  error: Error | null
  isStopped?: boolean
  onRetry?: () => void
  insight: { query: InsightTileProps['tile']['insight']['query'] }
  name: string
  height: number
  timezone: string
  lines?: readonly GoalLine[]
  notes?: readonly Annotation[]
  /** Not on shared pages: visitors must not see persons. */
  onPick?: ((actors: Actors) => void) | undefined
  legend?: boolean | undefined
  detailed?: boolean | undefined
}

export function TileResult({ answer, error, isStopped = false, onRetry, insight, name, height, timezone, lines = NO_LINES, notes, onPick, legend, detailed }: TileResultProps) {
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
          lines={lines}
          {...(notes && { notes })}
          legend={legend}
          detailed={detailed}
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
  const running = useIsFetching({ queryKey: ['query', teamId] }) + useIsFetching({ queryKey: widgetsKey(teamId) })
  const isRefreshing = running > 0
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
      // Those that nobody has seen yet load when they are.
      void client.invalidateQueries({ queryKey: widgetsKey(teamId) })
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
