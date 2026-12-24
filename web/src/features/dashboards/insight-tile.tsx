import { useIsFetching, useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { ListFilter, TriangleAlert } from 'lucide-react'
import { type MouseEvent, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react'

import { cachedAnswer, describeRun, explainQueryError, type QueryNode, type QuerySpec, refreshQuery, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ErrorState, Skeleton } from '@/components/states'
import { Tooltip } from '@/components/tooltip'
import { type Annotation, type ChartExports, ChartExportsSlot, type GoalLine } from '@/charts'
import { useAlertLines } from '@/features/alerts/lines'
import type { Annotation as Note } from '@/features/annotations/api'
import { type NotePlace, NotesMark } from '@/features/annotations/chart-notes'
import { NoteDialog, type NoteStart } from '@/features/annotations/note-dialog'
import { useNotes } from '@/features/annotations/on-charts'
import type { Actors } from '@/features/insights/actors'
import { InsightResult } from '@/features/insights/insight-result'
import { useKeptActors } from '@/features/insights/kept-actors'
import { LossMark } from '@/features/insights/loss'
import { PersonsPanel } from '@/features/insights/persons-panel'
import { describeDateRange } from '@/lib/date-range'
import { formatRelative } from '@/lib/format'

import { type DashboardFilters, type InsightAnswer, type Tile, toInsightAnswer } from './api'
import { hidesLegend } from './display-options'
import { InsightInfo } from './insight-info'
import { drawnQuery, innerQuery, insightName } from './names'
import type { ResultFilter } from './result-filter'
import { ResultMenu } from './result-menu'
import { Freshness, TileFrame, TileLoading, useWasSeen } from './tile'
import { tableOf, type TileTools } from './tile-tools'
import { widgetsKey } from './widgets/key'
import { zoomedDates } from './zoom'

interface InsightTileProps {
  tile: Tile & { insight: NonNullable<Tile['insight']> }
  spec: QuerySpec
  dashboard: { id: number; name: string }
  /** Whether the stored result was made with these filters. */
  isStoredFor: boolean
  /** The menu, which can ask the tile for its picture and its rows. */
  actions?: ((tools: TileTools) => ReactNode) | undefined
  movable?: boolean
  marked?: boolean
  /** Somebody has dragged over a time on the chart. */
  onZoom?: ((dates: Pick<DashboardFilters, 'date_from' | 'date_to' | 'explicitDate'>) => void) | undefined
  /** The result of this tile that filters the others. */
  resultFilter?: ResultFilter | undefined
  onResultFilter?: ((filter: ResultFilter | null) => void) | undefined
  /** Without it, name and description are only shown. */
  onDescribe?: ((change: { name?: string; description?: string }) => Promise<unknown>) | undefined
}

interface ResultPoint {
  x: number
  y: number
  actors: Actors | null
}

/** An insight on a dashboard. Calculates it once it comes into sight. */
export function InsightTile({ tile, spec, dashboard, isStoredFor, actions, movable = false, marked = false, onZoom, resultFilter, onResultFilter, onDescribe }: InsightTileProps) {
  const { team } = useCurrentProject()
  const { ref, seen } = useWasSeen()
  const run = useQueryRun(team.id, seen ? spec : null)
  const [actors, setActors] = useKeptActors(`tile ${tile.id}`)
  const frame = useRef<HTMLElement>(null)
  const chart = useRef<ChartExports | null>(null)
  /** While a right click asks what is under the mouse, the answer goes here and opens no list. */
  const asked = useRef<{ actors: Actors | null } | null>(null)
  const [point, setPoint] = useState<ResultPoint | null>(null)
  const [writing, setWriting] = useState<{ note: Note | null; start: NoteStart } | null>(null)
  const { insight } = tile
  const query = drawnQuery(insight.query, spec.filtersOverride)
  const lines = useAlertLines(team.id, seen ? { id: insight.id, query } : null)
  const notes = useNotes(team.id, seen ? query : null, { insight: insight.id, dashboards: [dashboard.id] })
  const stored = isStoredFor && insight.last_refresh ? insight : null
  const answer: InsightAnswer | null = run.data ? toInsightAnswer(run.data) : stored
  const name = insightName(insight)
  const { query: _, ...overrides } = spec
  const { ignoreDashboardFilters: ignoresAll = false, ...own } = tile.filters_overrides ?? {}
  const hasOwn = Object.values(own).some((value) => value !== null && value !== undefined)
  // The dates of the dashboard stand at its top.
  const ownDates = own.date_from != null || own.date_to != null

  const pick = (next: Actors) => {
    if (asked.current) asked.current.actors = next
    else setActors(next)
  }
  const openMenu = (event: { clientX: number; clientY: number; preventDefault: () => void }) => {
    const { target } = event as unknown as MouseEvent<HTMLElement>
    // Links and boxes keep the menu of the browser.
    if (!(target instanceof Element) || target.closest('a,input,textarea') || !frame.current?.querySelector('.dashboard-tile-result')?.contains(target)) return
    asked.current = { actors: null }
    // The charts know what is under the mouse when somebody clicks, so this is a click that opens nothing.
    target.dispatchEvent(new window.MouseEvent('click', { bubbles: true, cancelable: true, clientX: event.clientX, clientY: event.clientY }))
    const found = asked.current.actors
    asked.current = null
    if (!found && innerQuery(insight.query).kind !== 'HogQLQuery') return
    event.preventDefault()
    setPoint({ x: event.clientX, y: event.clientY, actors: found })
  }
  const place = { insight: { id: insight.id, name }, dashboard: { id: dashboard.id, name: dashboard.name || 'Untitled' } }
  const interval = innerQuery(query).interval
  const zoom =
    onZoom &&
    ((from: string, to: string) => {
      const dates = zoomedDates(from, to, typeof interval === 'string' ? interval : 'day')
      if (dates) onZoom(dates)
    })
  const tools: TileTools = {
    name,
    element: () => frame.current,
    table: () => tableOf(chart.current, answer),
    refresh: run.refresh,
    isRunning: run.isRunning,
  }
  return (
    <div ref={ref} className="h-full">
      <TileFrame
        frameRef={frame}
        color={tile.color}
        badge={tile.badge}
        movable={movable}
        marked={marked}
        onContextMenu={actions ? openMenu : undefined}
        description={tile.show_description ? insight.description : undefined}
        heading={
          ownDates || hasOwn || ignoresAll || insight.import_loss ? (
            <>
              {ownDates && <span>{describeDateRange({ date_from: own.date_from ?? null, date_to: own.date_to ?? null })}</span>}
              {ownDates && answer?.last_refresh && <Freshness at={answer.last_refresh} />}
              {hasOwn && (
                <Tooltip content="Tile filters merge with those of the dashboard, and win where both say something.">
                  <span tabIndex={0} className="flex items-center gap-1 rounded-sm text-warning">
                    <TriangleAlert size={12} aria-hidden /> Tile filters applied
                  </span>
                </Tooltip>
              )}
              {ignoresAll && (
                <Tooltip content="No filter of the dashboard counts for this insight. Those of the tile itself still do.">
                  <span tabIndex={0} className="flex items-center gap-1 rounded-sm">
                    <ListFilter size={12} aria-hidden /> Ignores dashboard filters
                  </span>
                </Tooltip>
              )}
              <LossMark loss={insight.import_loss} />
            </>
          ) : undefined
        }
        aside={
          <>
            {actions && (
              <span data-no-export className="shrink-0">
                <InsightInfo insight={insight} filters={spec.filtersOverride} computedAt={answer?.last_refresh ?? null} onChange={onDescribe} />
              </span>
            )}
            {run.isRunning && (
              <TileLoading text={describeRun(run)}>
                <Button size="sm" variant="ghost" onClick={run.cancel}>
                  Stop
                </Button>
              </TileLoading>
            )}
          </>
        }
        refresh={
          run.isRunning
            ? undefined
            : { label: `Refresh ${name}${answer?.last_refresh ? ` (computed ${formatRelative(answer.last_refresh)})` : ''}`, run: run.refresh }
        }
        actions={
          actions && (
            <span data-no-export className="flex items-center">
              {actions(tools)}
            </span>
          )
        }
        title={
          <Link
            to="/project/$teamId/insights/$shortId"
            params={{ teamId: team.id, shortId: insight.short_id }}
            // Or the page would show other numbers than this tile.
            search={{ dashboard: { ...overrides, id: dashboard.id } }}
            className="hover:underline"
          >
            {name}
          </Link>
        }
      >
        {(height) => (
          <ChartExportsSlot value={chart}>
            <TileResult
              answer={answer}
              error={run.error}
              isStopped={run.isCancelled}
              onRetry={run.refresh}
              insight={{ query }}
              lines={lines}
              notes={notes}
              name={name}
              height={height}
              timezone={team.timezone}
              onPick={pick}
              onZoom={zoom}
              noteSlot={(at) => (
                <NotesMark place={at} onNew={(day) => setWriting({ note: null, start: { ...place, day } })} onEdit={(note) => setWriting({ note, start: place })} />
              )}
            />
          </ChartExportsSlot>
        )}
      </TileFrame>
      {point && (
        <ResultMenu
          key={`${point.x} ${point.y}`}
          at={point}
          actors={point.actors}
          query={query}
          filters={spec.filtersOverride}
          isFiltered={resultFilter !== undefined && resultFilter.title === point.actors?.title}
          onFilter={onResultFilter && ((filter) => onResultFilter(filter && { ...filter, tile: tile.id }))}
          onPeople={setActors}
          onClose={() => setPoint(null)}
        />
      )}
      {writing && <NoteDialog {...writing} onClose={() => setWriting(null)} />}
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
  insight: { query: QueryNode }
  name: string
  height: number
  timezone: string
  lines?: readonly GoalLine[]
  notes?: readonly Annotation[]
  /** Not on shared pages: visitors must not see persons. */
  onPick?: ((actors: Actors) => void) | undefined
  legend?: boolean | undefined
  detailed?: boolean | undefined
  onZoom?: ((from: string, to: string) => void) | undefined
  /** Draws the marks of annotations, with what can be done with them. */
  noteSlot?: ((place: NotePlace) => ReactNode) | undefined
}

export function TileResult({ answer, error, isStopped = false, onRetry, insight, name, height, timezone, lines = NO_LINES, notes, onPick, legend, detailed, onZoom, noteSlot }: TileResultProps) {
  const problem = error && explainQueryError(error)
  const box = useRef<HTMLDivElement>(null)
  /** What stands around the drawing: its legend, the notes below it, a warning. */
  const [around, setAround] = useState(8)
  const hasAnswer = answer !== null
  useEffect(() => {
    const element = box.current
    if (!element) return
    const observer = new ResizeObserver(() => {
      const drawing = element.querySelector<HTMLElement>('.chart-body')
      if (drawing) setAround(element.offsetHeight - drawing.offsetHeight)
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [hasAnswer])
  if (answer) {
    return (
      <div ref={box} className="dashboard-tile-result px-2 pb-1">
        {problem && <Banner tone="warning">Could not refresh: {problem.detail}</Banner>}
        <InsightResult
          query={insight.query}
          results={answer.result}
          columns={answer.columns}
          types={answer.types}
          title={name}
          height={Math.max(120, height - around)}
          timezone={timezone}
          computedAt={answer.last_refresh ?? undefined}
          toolbar={false}
          lines={lines}
          {...(notes && { notes })}
          legend={legend ?? (hidesLegend(insight.query) ? false : undefined)}
          detailed={detailed}
          onPick={onPick}
          onZoom={onZoom}
          noteSlot={noteSlot}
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

export interface RefreshAll {
  refreshAll: () => void
  /** Stops everything that runs, also what is loaded for the first time. */
  cancel: () => void
  isRefreshing: boolean
  /** Of the last "refresh all". */
  progress: { done: number; total: number } | null
  /** When the oldest of the shown results was calculated. */
  lastRefresh: string | null
}

const AT_ONCE = 4

/** "Refresh all", by hand and every few minutes. The server runs a few at a time and lets the others wait. */
export function useRefreshAll(teamId: number, specs: readonly QuerySpec[], minutes: number | undefined): RefreshAll {
  const client = useQueryClient()
  const running = useIsFetching({ queryKey: ['query', teamId] }) + useIsFetching({ queryKey: widgetsKey(teamId) })
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null)
  /** Counts up with each round, so that one that was stopped ends. */
  const round = useRef(0)
  const key = JSON.stringify(specs)
  const all = useMemo(() => JSON.parse(key) as QuerySpec[], [key])
  const refreshAll = useCallback(() => {
    const mine = ++round.current
    const waiting = [...all]
    let done = 0
    setProgress({ done, total: all.length })
    const next = async (): Promise<void> => {
      const spec = waiting.shift()
      if (!spec || mine !== round.current) return
      await refreshQuery(client, teamId, spec)
      if (mine !== round.current) return
      done += 1
      setProgress({ done, total: all.length })
      return next()
    }
    void Promise.all(Array.from({ length: AT_ONCE }, next)).then(() => mine === round.current && setProgress(null))
    // Those that nobody has seen yet load when they are.
    void client.invalidateQueries({ queryKey: widgetsKey(teamId) })
  }, [client, all, teamId])
  const cancel = useCallback(() => {
    round.current += 1
    setProgress(null)
    void client.cancelQueries({ queryKey: ['query', teamId] })
    void client.cancelQueries({ queryKey: widgetsKey(teamId) })
  }, [client, teamId])
  useEffect(() => {
    if (minutes === undefined || !(minutes >= 1)) return
    const timer = setInterval(() => {
      // A tab that nobody sees needs no new numbers.
      if (document.visibilityState !== 'hidden') refreshAll()
    }, minutes * 60_000)
    return () => clearInterval(timer)
  }, [minutes, refreshAll])
  const times = all.flatMap((spec) => cachedAnswer(client, teamId, spec)?.last_refresh ?? [])
  return { refreshAll, cancel, isRefreshing: running > 0 || progress !== null, progress, lastRefresh: times.toSorted().at(0) ?? null }
}
