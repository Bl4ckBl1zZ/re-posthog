import { useMemo } from 'react'

import type { QueryNode } from '@/api/query'
import { type Annotation, BarChart, CategoryChart, type GoalLine, type LegendPosition, PieChart, SingleNumber, TimeSeriesChart } from '@/charts'
import { EmptyState } from '@/components/states'
import { LEGEND_PLACES } from '@/features/insights/query'

import { byName, byRow, type Choice, choose, isNumeric, isTime, type Looks, overTime, parts, type Rows, typesOf } from './chart-data'
import { fitLooks, formatOf, goalsOf, type SeriesKind } from './looks'
import { type Display, fromInsight, looksOf, NOT_DRAWN, type StoredLooks } from './node'

type Drawn = Exclude<Display, 'ActionsTable' | 'Auto'>

interface SqlChartProps {
  data: Rows
  choice: Choice
  display: Drawn
  looks: StoredLooks
  title: string
  /** IANA name of the time zone of the project. */
  timezone: string
  computedAt?: string | undefined
  height?: number | undefined
  toolbar?: boolean | undefined
  /** More lines across the chart, such as the limits of alerts. */
  lines?: readonly GoalLine[] | undefined
  /** Annotations, on charts over time. */
  notes?: readonly Annotation[] | undefined
}

/** Whether the X column has times, so that values become lines. */
export const isOverTime = ({ columns, types }: Rows, { x }: Choice) => x !== null && isTime(types[columns.indexOf(x)])

/** What fits the columns, for "Automatic": as in PostHog, but for heat maps, which do not exist here. */
export function drawnAs(display: Display, { types, rows }: Rows): Drawn | 'ActionsTable' {
  if (display !== 'Auto') return display
  if (!types.some(isNumeric)) return 'ActionsTable'
  if (types.some(isTime) && rows.length > 1) return 'ActionsLineGraph'
  return types.length === 1 ? 'BoldNumber' : 'ActionsBar'
}

export const kindOf = (display: Display): SeriesKind =>
  display === 'ActionsLineGraph' ? 'line' : display === 'ActionsAreaGraph' ? 'area' : 'bar'

/** The number of periods of a moving average, if one is wanted. */
const averageOf = ({ showMovingAverage, movingAverageIntervals = 3 }: Looks['look']) =>
  showMovingAverage === true && Number.isInteger(movingAverageIntervals) && movingAverageIntervals >= 2 ? movingAverageIntervals : undefined

/** The rows of a query as a chart. */
export function SqlChart({ data, choice, display, looks, title, timezone, computedAt, height = 360, toolbar, lines = [], notes = [] }: SqlChartProps) {
  const [first] = choice.y
  if (data.rows.length === 0) return <EmptyState title="No rows">There is nothing to draw.</EmptyState>
  if (first === undefined) return <EmptyState title="No column with numbers">Add one to the query, such as count().</EmptyState>
  const common = { title, height, ...(toolbar !== undefined && { toolbar }), ...(looks.look.showLegend === false && { legend: false }), legendPosition: LEGEND_PLACES.find((place) => place === looks.look.legendPosition) }
  if (display === 'BoldNumber') {
    const [one] = byRow({ ...data, rows: data.rows.slice(0, 1) }, { ...choice, y: [first] }).results
    return (
      <>
        <Notes notes={data.rows.length > 1 ? ['This is the first of several rows.'] : []} />
        <SingleNumber {...common} height={Math.min(height, 160)} value={one?.aggregated_value ?? null} format={formatOf(looks.columns[first]?.formatting)} />
      </>
    )
  }
  if (display === 'ActionsPie' || display === 'ActionsDonut') {
    const format = formatOf(looks.columns[first]?.formatting)
    return <PieChart {...common} results={parts(data, choice, { ...looks, kind: 'bar' })} donut={display === 'ActionsDonut'} format={format} />
  }
  return <Axes {...{ data, choice, display, looks, timezone, computedAt, lines, notes, common }} />
}

type AxesProps = Pick<SqlChartProps, 'data' | 'choice' | 'looks' | 'timezone' | 'computedAt'> & {
  display: Exclude<Drawn, 'ActionsPie' | 'ActionsDonut' | 'BoldNumber'>
  lines: readonly GoalLine[]
  notes: readonly Annotation[]
  common: { title: string; height: number; toolbar?: boolean; legend?: boolean; legendPosition: LegendPosition | undefined }
}

/** Lines, areas and bars. */
function Axes({ data, choice, display, looks, timezone, computedAt, lines, notes, common }: AxesProps) {
  const { look, columns } = looks
  const kind = kindOf(display)
  const stacked = display === 'ActionsStackedBar'
  const percent = stacked && look.stackBars100 === true
  const hasTimes = isOverTime(data, choice)
  const isFlat = display === 'ActionsBarValue'
  const made = useMemo(() => {
    const own = { look, columns, kind }
    const { labels = null, interval = 'day' as const, results, notes } = isFlat
      ? { ...byRow(data, choice, own), labels: null }
      : hasTimes
        ? { ...overTime(data, choice, own), labels: null }
        : { ...byName(data, choice, own), interval: undefined }
    return { labels, interval, notes, ...(isFlat ? { results, axes: [] } : fitLooks(results, look, percent)) }
  }, [data, choice, look, columns, kind, isFlat, hasTimes, percent])
  const { results, axes, labels, interval } = made
  const [only] = choice.y
  // Bars of one column have room for long names, and each can have a colour of its own.
  const isSimple = choice.y.length === 1 && choice.breakdown === null && results[0]?.look?.display === 'bar'
  const hasExtras = lines.length + (look.goalLines?.length ?? 0) > 0 || look.showNullsAsZero === true || axes[0]?.log === true || !!axes[0]?.name || !!look.xAxisLabel || results[0]?.look?.trend === true
  if (isFlat || (labels && isSimple && !hasExtras && !stacked)) {
    const bars = isFlat ? made : byRow(data, choice, { look, columns, kind })
    return (
      <>
        <Notes notes={bars.notes} />
        <BarChart {...common} results={bars.results} orientation={isFlat ? 'horizontal' : 'vertical'} />
      </>
    )
  }
  const extras = {
    stacked,
    percent,
    display: kind,
    axes,
    names: { x: typeof look.xAxisLabel === 'string' ? look.xAxisLabel : undefined },
    goalLines: [...goalsOf(look, results, percent), ...lines],
    showValues: look.showValuesOnSeries === true,
    average: averageOf(look),
    smooth: look.chartStyle?.curve === 'smooth',
  }
  return (
    <>
      <Notes notes={made.notes} />
      {labels ? (
        <CategoryChart {...common} {...extras} results={results} labels={labels} name={choice.x ?? only ?? 'Row'} />
      ) : (
        <TimeSeriesChart {...common} {...extras} annotations={notes} results={results} interval={interval} timezone={timezone} {...(computedAt !== undefined && { computedAt })} />
      )}
    </>
  )
}

function Notes({ notes }: { notes: readonly string[] }) {
  return notes.map((note) => (
    <p key={note} className="mb-2 text-xs text-muted">
      {note}
    </p>
  ))
}

/** What the server answers to SQL, in an insight or from the query endpoint. */
export interface SqlAnswer {
  results: unknown
  columns?: readonly string[] | null | undefined
  types?: readonly (readonly [name: string, type: string])[] | null | undefined
}

/** The parts of a table for a stored insight. */
export interface StoredTable {
  data: Rows
  looks: StoredLooks
  /** How PostHog draws it, if that does not exist here. */
  instead: string | undefined
}

/**
 * The parts of a chart or table for a stored insight, or `null` for one that is not SQL. Used by the pages
 * of insights and dashboards.
 */
export function storedSql(
  query: QueryNode,
  { results, columns, types }: SqlAnswer,
): { chart: Pick<SqlChartProps, 'data' | 'choice' | 'display' | 'looks'> } | { table: StoredTable } | null {
  const draft = fromInsight(query)
  if (!draft || !Array.isArray(results) || !columns) return null
  const rows = results.filter((row): row is unknown[] => Array.isArray(row))
  const data = { columns, rows, types: types?.length === columns.length ? types.map(([, type]) => type) : typesOf(columns, rows) }
  const looks = looksOf(draft)
  const display = drawnAs(draft.display, data)
  if (display !== 'ActionsTable') return { chart: { data, choice: choose(data, draft.chart), display, looks } }
  const stored = draft.base?.display
  return { table: { data, looks, instead: typeof stored === 'string' && Object.hasOwn(NOT_DRAWN, stored) ? NOT_DRAWN[stored] : undefined } }
}
