import { useMemo } from 'react'

import type { QueryNode } from '@/api/query'
import { type Annotation, BarChart, CategoryChart, type GoalLine, type LegendPosition, PieChart, SingleNumber, TimeSeriesChart } from '@/charts'
import { EmptyState } from '@/components/states'
import { LEGEND_PLACES } from '@/features/insights/query'
import { axisExtras } from '@/features/insights/sql-extras'

import { byName, byRow, type Choice, choose, isNumeric, isTime, type Looks, overTime, parts, type Rows, toLabel, typesOf, writeTime } from './chart-data'
import { BoxChart } from './charts/BoxChart'
import { boxesOf, heatColumns, isHeat, metricOf, pointColumns, pointsOf, settingOf } from './charts/data'
import { FlatBars, type FlatGroup } from './charts/FlatBars'
import { HeatMap } from './charts/HeatMap'
import { MetricChart } from './charts/MetricChart'
import { Notes } from './charts/parts'
import { ProportionBar } from './charts/ProportionBar'
import { ScatterChart } from './charts/ScatterChart'
import { type BoxSettings, fitLooks, formatOf, goalsOf, type HeatSettings, isSmooth, legendPlace, type MetricSettings, pieOf, record, type SeriesKind, seriesLook, withUsual } from './looks'
import { type Display, fromInsight, isUnknown, looksOf, type StoredLooks } from './node'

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

/** What fits the columns, for "Auto". */
export function drawnAs(display: Display, data: Rows): Drawn | 'ActionsTable' {
  const { types, rows } = data
  if (display !== 'Auto') return display
  if (!types.some(isNumeric)) return 'ActionsTable'
  if (types.some(isTime) && rows.length > 1) return 'ActionsLineGraph'
  if (isHeat(data)) return 'TwoDimensionalHeatmap'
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
  const look = useMemo(() => withUsual(looks.look), [looks.look])
  if (data.rows.length === 0) return <EmptyState title="No rows">There is nothing to draw.</EmptyState>
  const plain = { title, height, ...(toolbar !== undefined && { toolbar }), legendPosition: LEGEND_PLACES.find((place) => place === look.legendPosition) ?? legendPlace(display) }
  // As in PostHog, only a bar of shares has one without being asked.
  const common = { ...plain, legend: look.showLegend === true }
  if (display === 'TwoDimensionalHeatmap') {
    const settings = settingOf<HeatSettings>(look, 'heatmap')
    const { value } = heatColumns(data, settings)
    return <HeatMap {...plain} data={data} settings={settings} format={formatOf(value === null ? {} : looks.columns[value]?.formatting)} />
  }
  if (display === 'BoxPlot') {
    return <BoxChart {...common} look={look} boxes={boxesOf(data, settingOf<BoxSettings>(look, 'boxPlot'))} format={formatOf(first === undefined ? {} : looks.columns[first]?.formatting)} />
  }
  if (display === 'ScatterPlot') {
    const { x, y } = pointColumns(data, choice)
    const sets = pointsOf(data, { x, y, breakdown: null })
    const own = y.map((name) => seriesLook(looks.columns[name], 'line'))
    return <ScatterChart {...common} sets={sets} xName={x ?? ''} looks={own} look={look} />
  }
  if (first === undefined) return <EmptyState title="No column with numbers">Add one to the query, such as count().</EmptyState>
  if (display === 'BoldNumber') {
    const [one] = byRow({ ...data, rows: data.rows.slice(0, 1) }, { ...choice, y: [first] }).results
    return (
      <>
        <Notes notes={data.rows.length > 1 ? ['This is the first of several rows.'] : []} />
        <SingleNumber {...common} height={Math.min(height, 160)} value={one?.aggregated_value ?? null} format={formatOf(looks.columns[first]?.formatting)} />
      </>
    )
  }
  if (display === 'Metric') {
    const settings = settingOf<MetricSettings>(look, 'metric')
    const xAt = choice.x === null ? -1 : data.columns.indexOf(choice.x)
    const labels = data.rows.map((row, index) => (xAt < 0 ? String(index + 1) : toLabel(row[xAt])))
    return <MetricChart {...plain} metric={metricOf(data, first, settings)} settings={settings} labels={labels} format={formatOf(looks.columns[first]?.formatting)} />
  }
  if (display === 'ActionsProportionBar') {
    const legend = typeof look.showLegend === 'boolean' ? { legend: look.showLegend } : {}
    return <ProportionBar {...plain} {...legend} parts={parts(data, choice, { ...looks, kind: 'bar' })} settings={pieOf(look, true)} format={formatOf(looks.columns[first]?.formatting)} />
  }
  if (display === 'ActionsPie' || display === 'ActionsDonut') {
    const format = formatOf(looks.columns[first]?.formatting)
    const { sliceContent, valueDisplay, showTotal } = pieOf(look)
    const inside = sliceContent === 'labels' ? 'names' : sliceContent
    return <PieChart {...common} inside={inside} showValues={valueDisplay === 'absolute'} total={showTotal} results={parts(data, choice, { ...looks, kind: 'bar' })} every donut={display === 'ActionsDonut'} format={format} />
  }
  return <Axes {...{ data, choice, display, looks: { ...looks, look }, timezone, computedAt, lines, notes, common }} />
}

type AxesProps = Pick<SqlChartProps, 'data' | 'choice' | 'looks' | 'timezone' | 'computedAt'> & {
  display: 'ActionsLineGraph' | 'ActionsAreaGraph' | 'ActionsBar' | 'ActionsStackedBar' | 'ActionsBarValue'
  lines: readonly GoalLine[]
  notes: readonly Annotation[]
  common: { title: string; height: number; toolbar?: boolean; legend: boolean; legendPosition: LegendPosition }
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
  // Only the simple bars can each have a colour of their own.
  const isByCategory = look.colorBarsByCategory === true && display === 'ActionsBar' && choice.y.length === 1 && choice.breakdown === null && results[0]?.look?.display === 'bar'
  const hasExtras = lines.length + (look.goalLines?.length ?? 0) > 0 || look.showNullsAsZero === true || axes[0]?.log === true || !!axes[0]?.name || !!look.xAxisLabel || results[0]?.look?.trend === true
  const extras = {
    ...axisExtras(look),
    stacked,
    percent,
    display: kind,
    axes,
    names: { x: typeof look.xAxisLabel === 'string' ? look.xAxisLabel : undefined },
    goalLines: [...goalsOf(look, results, percent), ...lines],
    showValues: look.showValuesOnSeries === true,
    average: averageOf(look),
    smooth: isSmooth(look),
  }
  if (isFlat) {
    const xAt = choice.x === null ? -1 : data.columns.indexOf(choice.x)
    const step = Math.max(1, choice.y.length)
    const nameOf = (name: string) => record<{ label?: string }>(columns[name]?.display).label || name
    const groups = Array.from({ length: Math.floor(results.length / step) }, (_, row): FlatGroup => ({
      name: xAt < 0 ? `Row ${row + 1}` : writeTime(data.rows[row]?.[xAt], data.types[xAt], look.xAxisDateFormat, timezone),
      bars: results.slice(row * step, (row + 1) * step).map((one, order) => ({ ...one, label: nameOf(choice.y[order] ?? '') })),
    }))
    // Lines that follow from the numbers need those of a column together.
    const columnsOf = choice.y.map((name, order) => ({ ...results[order]!, label: nameOf(name), data: groups.map(({ bars }) => bars[order]?.aggregated_value ?? null) }))
    return (
      <>
        <Notes notes={made.notes} />
        <FlatBars {...common} groups={groups} look={look} goals={[...goalsOf(look, columnsOf), ...lines]} valueLook={extras.valueLook} />
      </>
    )
  }
  if (labels && isByCategory && !hasExtras) {
    const bars = byRow(data, choice, { look, columns, kind })
    return (
      <>
        <Notes notes={bars.notes} />
        <BarChart {...common} results={bars.results} showValues={look.showValuesOnSeries === true} orientation="vertical" />
      </>
    )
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
  return { table: { data, looks, instead: isUnknown(stored) ? stored : undefined } }
}
