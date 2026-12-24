import { Ban, Columns2, Copy, Download, Settings, Share2 } from 'lucide-react'
import { type ReactNode, type RefObject, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'

import { describeRun, explainQueryError, type QueryAnswer, type QueryNode, type QueryRun } from '@/api/query'
import { ChartCaution } from '@/charts'
import { saveCsv, saveJson } from '@/charts/core/save-rows'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ErrorBoundary } from '@/components/error-boundary'
import { Menu, MenuItem } from '@/components/menu'
import { Kbd } from '@/components/page'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { type Place, useNotes } from '@/features/annotations/on-charts'
import { hasPersons, SaveAsCohort } from '@/features/cohorts/save-as-cohort'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import { choose, type Rows } from './chart-data'
import { COPIES, type CopyFormat, saveExcel, toObjects } from './copy'
import { DisplaySelect } from './display-select'
import { Grid } from './grid'
import { SettingsBar } from './looks-editor'
import { type ChartSettings, type Display, type Draft, isUnknown, looksOf } from './node'
import { startResize, useStored } from './panes'
import { drawnAs, SqlChart } from './sql-chart'
import type { OutputTab } from './store'

type Row = readonly unknown[]

interface ResultsProps {
  run: QueryRun<Row[]>
  teamId: number
  /** What gave the result. */
  query: QueryNode | undefined
  title: string
  timezone: string
  display: Display
  chart: ChartSettings
  /** The insight that it was opened from. */
  base: Draft['base']
  tab: OutputTab
  onTab: (tab: OutputTab) => void
  onDisplay: (display: Display) => void
  onChart: (chart: ChartSettings) => void
  onShare: () => void
  /** Whose annotations are drawn. */
  place: Place
  /** A doubt about the numbers, for exports. */
  caution: string | null
}

const toRows = ({ columns, types, results }: QueryAnswer<Row[]>): Rows => ({
  columns: columns ?? [],
  types: types?.map(([, type]) => type) ?? [],
  rows: results,
})

const RUN_HINT = (
  <>
    Press <Kbd>⌘</Kbd> or <Kbd>Ctrl</Kbd> <Kbd>↵</Kbd> to run the query at your cursor. Separate multiple statements with <code>;</code> to run them independently.
  </>
)

/** The answer to a query as rows and as a chart, one or both, with what can be done with it. */
export function Results(props: ResultsProps) {
  const { run, teamId, query, title, display, chart, base, tab, onTab, onDisplay, onChart, onShare, caution } = props
  const { data } = run
  const [isSplit, setSplit] = useStored('sql-split', false)
  const [hasSettings, setHasSettings] = useStored('sql-settings', true)
  const [share, setShare] = useStored('sql-split-share', 50)
  const [wrap, setWrap] = useState(false)
  const body = useRef<HTMLDivElement>(null)
  const rows = useMemo(() => data && toRows(data), [data])
  const looks = useMemo(() => looksOf({ chart, base }), [chart, base])
  const showsRows = isSplit || tab === 'results'
  const showsChart = isSplit || tab === 'visualization'
  const hasRows = !!rows && rows.rows.length > 0
  const table = rows && { columns: rows.columns, rows: rows.rows }

  const copy = (format: CopyFormat) => {
    if (!table) return
    copyText(COPIES[format](table)).then(
      () => toast.success(`Copied ${plural(table.rows.length, 'row')} as ${format}`),
      () => toast.error('Could not copy'),
    )
  }
  const resultActions = (
    <>
      {data && query && hasRows && hasPersons(data.columns ?? []) && <SaveAsCohort teamId={teamId} name={title} query={query} />}
      <Menu align="end" trigger={<Button size="sm" variant="ghost" icon={<Copy size={14} aria-hidden />} disabled={!hasRows}>Copy</Button>}>
        {(['CSV', 'JSON', 'Excel', 'Markdown'] as const).map((format) => (
          <MenuItem key={format} onSelect={() => copy(format)}>
            {format}
          </MenuItem>
        ))}
      </Menu>
      <Menu align="end" trigger={<Button size="sm" variant="ghost" icon={<Download size={14} aria-hidden />} disabled={!hasRows}>Export</Button>}>
        <MenuItem onSelect={() => table && saveCsv(title, table.columns, table.rows, caution)}>CSV</MenuItem>
        <MenuItem onSelect={() => table && saveExcel(title, table)}>XLSX</MenuItem>
        <MenuItem onSelect={() => table && saveJson(title, toObjects(table))}>JSON</MenuItem>
      </Menu>
      <Button size="sm" variant="ghost" icon={<Share2 size={14} aria-hidden />} onClick={onShare}>
        Share
      </Button>
    </>
  )
  const chartActions = (
    <>
      <DisplaySelect value={display} data={rows} onChange={onDisplay} />
      <IconButton size="sm" label="Visualization settings" aria-pressed={hasSettings} variant={hasSettings ? 'secondary' : 'ghost'} icon={<Settings size={14} aria-hidden />} onClick={() => setHasSettings(!hasSettings)} />
    </>
  )
  const tabButton = (value: OutputTab, label: string) => (
    <button
      type="button"
      role="tab"
      id={`sql-tab-${value}`}
      aria-controls="sql-output"
      aria-selected={tab === value}
      tabIndex={tab === value ? 0 : -1}
      onClick={() => onTab(value)}
      onKeyDown={(event) => {
        if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return
        const other = value === 'results' ? 'visualization' : 'results'
        onTab(other)
        document.getElementById(`sql-tab-${other}`)?.focus()
      }}
      className={cx('h-10 shrink-0 border-b-2 px-1 font-medium outline-offset-[-2px]', tab === value ? 'border-accent text-text' : 'border-transparent text-muted hover:text-text')}
    >
      {label}
    </button>
  )
  const split = (
    <IconButton
      size="sm"
      label={isSplit ? 'Exit split view and show only the results' : 'Split view: show the results and the visualization side by side'}
      aria-pressed={isSplit}
      variant={isSplit ? 'secondary' : 'ghost'}
      icon={<Columns2 size={14} aria-hidden />}
      onClick={() => {
        if (isSplit) onTab('results')
        setSplit(!isSplit)
      }}
    />
  )
  const bar = 'flex min-h-[41px] shrink-0 items-center gap-2 overflow-x-auto border-b border-line px-2'

  return (
    <section aria-label="Results" className="flex min-h-0 min-w-0 flex-1 flex-col bg-surface">
      {!isSplit && (
        <div className={bar}>
          {split}
          <div role="tablist" aria-label="Output" className="flex gap-3">
            {tabButton('results', 'Results')}
            {tabButton('visualization', 'Visualization')}
          </div>
          <div className="ml-auto flex shrink-0 items-center gap-1">{showsRows ? resultActions : chartActions}</div>
        </div>
      )}
      <div ref={body} id="sql-output" {...(!isSplit && { role: 'tabpanel', 'aria-labelledby': `sql-tab-${tab}` })} className={cx('flex min-h-0 flex-1', isSplit && 'max-md:flex-col')}>
        {showsRows && (
          <div aria-label="Rows of the result" role="group" className="flex min-h-0 min-w-0 flex-col max-md:w-full! max-md:flex-1" style={isSplit ? { width: `${share}%`, minWidth: 256 } : { width: '100%' }}>
            {isSplit && (
              <div className={bar}>
                {split}
                <span className="font-medium">Results</span>
                <div className="ml-auto flex shrink-0 items-center gap-1">{resultActions}</div>
              </div>
            )}
            <Answer run={run} idle={<EmptyState title="No result yet">Query results will appear here. {RUN_HINT}</EmptyState>}>
              {rows && (
                <Grid
                  label="Rows"
                  data={rows}
                  look={looks.table}
                  onLook={(next) => onChart({ ...chart, table: next })}
                  isVirtual
                  canOpen
                  wrap={wrap}
                  empty={<EmptyState title="Query produced no results">The query worked, and nothing fits its conditions.</EmptyState>}
                />
              )}
            </Answer>
          </div>
        )}
        {isSplit && (
          <div
            role="separator"
            aria-orientation="vertical"
            aria-label="Width of the results"
            aria-valuenow={Math.round(share)}
            aria-valuemin={20}
            aria-valuemax={80}
            tabIndex={0}
            onPointerDown={startResize(({ x }) => {
              const box = body.current?.getBoundingClientRect()
              if (box) setShare(Math.min(80, Math.max(20, ((x - box.x) / box.width) * 100)))
            })}
            onKeyDown={(event) => {
              const by = event.key === 'ArrowLeft' ? -5 : event.key === 'ArrowRight' ? 5 : 0
              if (by !== 0) setShare(Math.min(80, Math.max(20, share + by)))
            }}
            className="w-1 shrink-0 cursor-col-resize touch-none border-l border-line hover:bg-accent max-md:hidden"
          />
        )}
        {showsChart && (
          <div aria-label="Visualization" role="group" className="flex min-h-0 min-w-0 flex-1 flex-col max-md:border-t max-md:border-line">
            {isSplit && (
              <div className={bar}>
                <span className="font-medium">Visualization</span>
                <div className="ml-auto flex shrink-0 items-center gap-1">{chartActions}</div>
              </div>
            )}
            <Answer run={run} idle={<EmptyState title="No result yet">Query results will be visualized here. {RUN_HINT}</EmptyState>}>
              {data && rows && (hasRows ? <Visualization {...props} data={rows} looks={looks} computedAt={data.last_refresh} hasSettings={hasSettings} wrap={wrap} onWrap={setWrap} /> : <EmptyState title="Query produced no results">There is nothing to draw.</EmptyState>)}
            </Answer>
          </div>
        )}
      </div>
      <Status run={run} />
    </section>
  )
}

/** What there is of a result: itself, a fault, or that it is on its way. */
function Answer({ run, idle, children }: { run: QueryRun<Row[]>; idle: ReactNode; children: ReactNode }) {
  const { data, error, isRunning, isOutdated, isCancelled, refresh } = run
  const problem = error && explainQueryError(error)
  let content: ReactNode = idle
  if (data && !(problem && isOutdated)) {
    return (
      <div aria-busy={isRunning} className={cx('flex min-h-0 flex-1 flex-col transition-[filter]', isOutdated && 'grayscale')}>
        {problem && (
          <div className="p-3">
            <Banner tone="warning">Could not refresh: {problem.detail}</Banner>
          </div>
        )}
        <div className="flex min-h-0 flex-1 flex-col">
          <ErrorBoundary retryOnChange>{children}</ErrorBoundary>
        </div>
      </div>
    )
  }
  if (problem) content = <ErrorState title={problem.title} error={new Error(problem.detail)} {...(problem.canRetry && { onRetry: refresh })} />
  else if (isRunning) {
    content = (
      <div className="h-full p-4">
        <Skeleton className="h-full min-h-24 w-full" />
      </div>
    )
  } else if (isCancelled) {
    content = (
      <EmptyState icon={<Ban size={20} aria-hidden />} title="Stopped" action={<Button onClick={refresh}>Run again</Button>}>
        The query was stopped before it was done.
      </EmptyState>
    )
  }
  return <div className="min-h-0 flex-1 overflow-y-auto">{content}</div>
}

/** How long the query has run, in milliseconds. `null`: it did not run here, but came from what is kept. */
function useElapsed(isRunning: boolean): number | null {
  const [elapsed, setElapsed] = useState<number | null>(null)
  useEffect(() => {
    if (!isRunning) return
    const start = performance.now()
    const tick = () => setElapsed(performance.now() - start)
    const timer = setInterval(tick, 100)
    return () => {
      clearInterval(timer)
      tick()
    }
  }, [isRunning])
  return elapsed
}

const LIMIT = 'These are only the first rows, also in a copy or export. Write a larger LIMIT to get more, up to 50,000.'

function Status({ run }: { run: QueryRun<Row[]> }) {
  const { data, isRunning, isOutdated, error } = run
  const elapsed = useElapsed(isRunning)
  return (
    <div className="flex min-h-8 shrink-0 items-center gap-2 overflow-x-auto border-t border-line px-3 text-xs whitespace-nowrap text-muted">
      <span role="status">{isRunning ? (elapsed !== null && elapsed > 1000 ? describeRun(run) : '') : data && !isOutdated ? `${plural(data.results.length, 'row')}${data.hasMore ? ', there are more' : ''}` : ''}</span>
      {data?.hasMore && !isRunning && !isOutdated && (
        <span title={LIMIT} className="truncate">
          · Write a larger <code>LIMIT</code> to get more, up to 50,000
        </span>
      )}
      {data && !isRunning && !isOutdated && (
        <span>
          · Calculated <TimeAgo value={data.last_refresh} />
        </span>
      )}
      {elapsed !== null && <span className={cx('ml-auto tabular-nums', error && 'text-danger')}>{(elapsed / 1000).toFixed(elapsed < 1000 ? 2 : 1)}s</span>}
    </div>
  )
}

function useHeight(ref: RefObject<HTMLElement | null>): number {
  const [height, setHeight] = useState(0)
  useLayoutEffect(() => {
    const element = ref.current
    if (!element) return
    const update = () => setHeight(element.clientHeight)
    update()
    const observer = new ResizeObserver(update)
    observer.observe(element)
    return () => observer.disconnect()
  }, [ref])
  return height
}

interface VisualizationProps extends ResultsProps {
  data: Rows
  looks: ReturnType<typeof looksOf>
  computedAt: string
  hasSettings: boolean
  wrap: boolean
  onWrap: (wrap: boolean) => void
}

/** Room for the buttons, the legend and the notes around a drawing. */
const AROUND = 96

function Visualization({ teamId, place: where, data, title, timezone, display, chart, base, looks, onChart, caution, computedAt, hasSettings, wrap, onWrap }: VisualizationProps) {
  const choice = useMemo(() => choose(data, chart), [data, chart])
  const drawn = drawnAs(display, data)
  // Annotations go by the settings as they are now, also those that are not saved.
  const node = useMemo((): QueryNode => ({ kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery' }, chartSettings: looks.look }), [looks.look])
  const notes = useNotes(teamId, node, where)
  const place = useRef<HTMLDivElement>(null)
  const height = useHeight(place)
  return (
    <div className="flex min-h-0 flex-1 max-md:flex-col">
      {hasSettings && <SettingsBar data={data} choice={choice} display={drawn} chart={chart} looks={looks} onChange={onChart} wrap={wrap} onWrap={onWrap} />}
      <div ref={place} className={cx('min-h-0 min-w-0 flex-1 overflow-auto', drawn !== 'ActionsTable' && 'p-4')}>
        {drawn === 'ActionsTable' ? (
          <>
            {display === 'ActionsTable' && isUnknown(base?.display) && (
              <p className="p-3 text-xs text-muted">PostHog draws this in another way ({base?.display}), which does not exist here. It stays so until you choose something else.</p>
            )}
            <Grid label={title} data={data} look={looks.table} onLook={(table) => onChart({ ...chart, table })} isVirtual wrap={wrap} />
          </>
        ) : (
          <ChartCaution value={caution}>
            <SqlChart data={data} choice={choice} display={drawn} looks={looks} notes={notes} title={title} timezone={timezone} computedAt={computedAt} height={Math.max(160, height - AROUND)} />
          </ChartCaution>
        )}
      </div>
    </div>
  )
}
