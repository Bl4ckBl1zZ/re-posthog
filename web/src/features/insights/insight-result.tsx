import { use, useMemo, useState } from 'react'

import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import type { QueryNode } from '@/api/query'
import {
  type Annotation,
  BarChart,
  BoxPlot,
  type BoxPlotResult,
  type FunnelStep,
  type FunnelStepsResult,
  type FunnelTimeToConvertResult,
  FunnelChart,
  FunnelTrendChart,
  type FunnelTrendResult,
  type GoalLine,
  HeatTable,
  type Interval,
  LifecycleChart,
  type LifecycleResult,
  type PathsLink,
  PathsChart,
  PeriodHeatmap,
  PieChart,
  RetentionCurves,
  type RetentionResult,
  RetentionTable,
  SingleNumber,
  StickinessChart,
  type StickinessResult,
  TimeSeriesChart,
  TimeToConvertChart,
  type TrendPoint,
  type TrendResult,
  type ValueFormat,
  type ValueFormatKind,
  WeekHeatmap,
  type WeekResult,
  WorldMap,
  breakdownLabel,
  formatDuration,
  formatShare,
} from '@/charts'

import { SqlCell } from '@/features/sql/cell'
import { SqlChart, storedSql } from '@/features/sql/sql-chart'
import { SqlTable } from '@/features/sql/sql-table'

import { DashboardColors, fixedSlots, withFixedColors, withoutOwnColors } from './breakdown-colors'
import { type Actors, funnelActors, lifecycleActors, pathActors, retentionActors, stickinessActors, trendActors } from './actors'
import { hiddenInFunnel, withFunnelColors, withStepColors } from './funnel-looks'
import { hiddenOf, isStacked as isStack, withLooks } from './looks'
import {
  CONFIDENCE,
  displayOf,
  drawnLike,
  type InsightQuery,
  isInsightQuery,
  movingAverageOf,
  optionalSteps,
  periodOf,
  sourceOf,
  sumsProperty,
} from './query'
import { useOwnColors, WithTheme } from './themes'

export interface InsightResultProps {
  /** The stored query of an insight, with or without the node around it. */
  query: QueryNode
  /** `results` of the query, or `result` of an insight. */
  results: unknown
  columns?: string[] | null | undefined
  /** Name and ClickHouse type of each column, for SQL. */
  types?: [name: string, type: string][] | null | undefined
  /** Name for screen readers and of exported files. */
  title: string
  /** IANA name of the time zone of the project. */
  timezone: string
  /** When it was calculated. */
  computedAt?: string | undefined
  height?: number | undefined
  /** Buttons for the table and for CSV and PNG. */
  toolbar?: boolean
  /** The limits of its alerts. */
  lines?: readonly GoalLine[]
  /** Annotations, for charts over time. */
  notes?: readonly Annotation[]
  /** Someone wants to see the persons behind a value. */
  onPick?: ((actors: Actors) => void) | undefined
  /** Trends only: `false` hides the legend, also one that the insight has. */
  legend?: boolean | undefined
  /** Trends only: a table with every value below the chart. */
  detailed?: boolean | undefined
}

/**
 * Draws the result of an insight. Asks the server for nothing, so tiles, shared pages and the editor can
 * all use it. Uses the charts, so import it only in lazy pages.
 */
export function InsightResult({ query, results, ...props }: InsightResultProps) {
  const source = sourceOf(query)
  if (results === null || results === undefined) {
    return <EmptyState title="Not calculated yet">Refresh to calculate the result.</EmptyState>
  }
  if (!isInsightQuery(source)) {
    const { columns, types, title, timezone, computedAt, height, toolbar } = props
    const sql = storedSql(query, { results, columns, types })
    if (sql && 'chart' in sql) return <SqlChart {...sql.chart} {...{ title, timezone, computedAt, height, toolbar, lines: props.lines, notes: props.notes }} />
    if (sql) return <SqlTable data={sql.table.data} look={sql.table.looks.table} title={title} instead={sql.table.instead} />
    return <Rows results={results} {...props} />
  }
  return (
    <WithTheme id={source.dataColorTheme}>
      <Chart query={source} results={results} {...props} />
    </WithTheme>
  )
}

type PartProps = Omit<InsightResultProps, 'query'> & { query: InsightQuery }

const FORMATS: readonly string[] = ['numeric', 'short', 'duration', 'duration_ms', 'percentage', 'percentage_scaled', 'currency']

/** How the values of trends are written. */
export function formatOf({ trendsFilter: filter = {} }: InsightQuery): ValueFormat {
  const kind = filter.aggregationAxisFormat ?? 'numeric'
  return {
    kind: (FORMATS.includes(kind) ? kind : 'numeric') as ValueFormatKind,
    ...(filter.aggregationAxisPrefix && { prefix: filter.aggregationAxisPrefix }),
    ...(filter.aggregationAxisPostfix && { postfix: filter.aggregationAxisPostfix }),
    ...(typeof filter.decimalPlaces === 'number' && { decimals: filter.decimalPlaces }),
    ...(typeof filter.minDecimalPlaces === 'number' && { minDecimals: filter.minDecimalPlaces }),
  }
}

function goals(lines: { label: string; value: number; displayIfCrossed?: boolean | undefined }[] | undefined): GoalLine[] {
  return (lines ?? []).map(({ label, value, displayIfCrossed }) => ({
    label,
    value,
    ...(displayIfCrossed !== undefined && { displayIfCrossed }),
  }))
}

function Chart(props: PartProps) {
  const { query, results: plain, title, height, toolbar = true, timezone, computedAt, onPick } = props
  const around = use(DashboardColors)
  const hasOwnTheme = useOwnColors() !== undefined
  const results = useMemo(() => (query.kind === 'RetentionQuery' ? withFixedColors(query, plain, around, hasOwnTheme) : plain), [query, plain, around, hasOwnTheme])
  const chart = { title, toolbar, ...(height !== undefined && { height }) }
  const time = { timezone, ...(computedAt !== undefined && { computedAt }) }
  const interval = periodOf(query) as Interval
  const pick = <Point,>(find: (query: InsightQuery, point: Point) => Actors | null) =>
    onPick && {
      onPointClick: (point: Point) => {
        const actors = find(query, point)
        if (actors) onPick(actors)
      },
    }
  switch (query.kind) {
    case 'TrendsQuery':
      return props.detailed ? (
        <>
          <Trends {...props} />
          <Numbers {...props} />
        </>
      ) : (
        <Trends {...props} />
      )
    case 'FunnelsQuery':
      return <Funnel {...props} />
    case 'RetentionQuery': {
      const { display, retentionReference, meanRetentionCalculation, goalLines, cohortLabelStartIndex, selectedInterval, showMeanLine, showTrendLines } =
        query.retentionFilter ?? {}
      const list = results as RetentionResult[]
      const shared = {
        ...chart,
        ...time,
        interval,
        results: list,
        reference: retentionReference === 'previous' ? ('previous' as const) : ('total' as const),
        mean: meanRetentionCalculation === 'weighted' ? ('weighted' as const) : ('simple' as const),
        start: cohortLabelStartIndex ?? 0,
        ...(sumsProperty(query.retentionFilter) && { format: { kind: 'numeric' } as const }),
        ...pick(retentionActors(list)),
      }
      const curves = (
        <RetentionCurves
          {...shared}
          goalLines={goals(goalLines)}
          period={selectedInterval ?? undefined}
          withAverage={showMeanLine === true}
          trends={showTrendLines === true}
        />
      )
      const table = <RetentionTable {...shared} />
      if (around === null) return display === 'ActionsLineGraph' ? curves : table
      // On a dashboard it is the table, unless something else was chosen for there.
      const onDashboard = query.retentionFilter?.dashboardDisplay
      if (onDashboard === 'graph_only') return curves
      return onDashboard === 'all' ? (
        <>
          {curves}
          {table}
        </>
      ) : (
        table
      )
    }
    case 'PathsQuery':
      return <PathsChart {...chart} results={results as PathsLink[]} wholeAddresses={query.pathsFilter?.showFullUrls === true} {...pick(pathActors)} />
    case 'StickinessQuery': {
      const { display, computedAs } = query.stickinessFilter ?? {}
      return (
        <StickinessChart
          {...chart}
          interval={interval}
          results={results as StickinessResult[]}
          cumulative={computedAs === 'cumulative'}
          display={display?.includes('Bar') ? 'bar' : 'line'}
          showValues={query.stickinessFilter?.showValuesOnSeries === true}
          {...drawnLike(query.stickinessFilter ?? {})}
          {...pick(stickinessActors)}
        />
      )
    }
    case 'LifecycleQuery': {
      const { toggledLifecycles: shown, showValuesOnSeries, stacked } = query.lifecycleFilter ?? {}
      const list = (results as LifecycleResult[]).filter(({ status }) => !shown || shown.includes(status))
      return (
        <LifecycleChart
          {...chart}
          {...time}
          legendPosition={drawnLike(query.lifecycleFilter ?? {}).legendPosition}
          interval={interval}
          results={list}
          showValues={showValuesOnSeries === true}
          stacked={stacked !== false}
          {...pick(lifecycleActors)}
        />
      )
    }
  }
}

/** What somebody hides or shows here is for now, until other ones are stored as hidden. */
function useStoredHidden(stored: string[]) {
  const [toggled, setToggled] = useState<{ from: string; keys: string[] } | null>(null)
  const from = stored.join()
  return { hidden: toggled?.from === from ? toggled.keys : stored, onHiddenChange: (keys: string[]) => setToggled({ from, keys }) }
}

function Funnel({ query, results, title, height, toolbar = true, timezone, computedAt, notes = [], onPick }: PartProps) {
  const around = use(DashboardColors)
  const hasOwnTheme = useOwnColors() !== undefined
  const filter = useMemo(() => query.funnelsFilter ?? {}, [query])
  const { funnelVizType, layout, funnelStepReference, goalLines, breakdownSorting } = filter
  const colored = useMemo(() => {
    if (funnelVizType === 'time_to_convert') return []
    const own =
      funnelVizType === 'trends' ? withFunnelColors(filter, results as FunnelTrendResult[], hasOwnTheme) : withStepColors(filter, results as FunnelStepsResult, hasOwnTheme)
    return withFixedColors(query, own, around, hasOwnTheme)
  }, [query, filter, funnelVizType, results, around, hasOwnTheme])
  const { smooth, legendPosition } = drawnLike(filter)
  const chart = { title, toolbar, legendPosition, ...(height !== undefined && { height }) }
  const stored = useMemo(() => (funnelVizType === 'time_to_convert' ? [] : hiddenInFunnel(filter, results as FunnelTrendResult[])), [filter, funnelVizType, results])
  const legend = useStoredHidden(stored)
  const pick = <Point,>(find: (query: InsightQuery, point: Point) => Actors | null) =>
    onPick && {
      onPointClick: (point: Point) => {
        const actors = find(query, point)
        if (actors) onPick(actors)
      },
    }
  if (funnelVizType === 'time_to_convert') {
    return <TimeToConvertChart {...chart} results={results as FunnelTimeToConvertResult | FunnelTimeToConvertResult[]} />
  }
  if (funnelVizType === 'trends') {
    return (
      <FunnelTrendChart
        {...chart}
        {...legend}
        timezone={timezone}
        {...(computedAt !== undefined && { computedAt })}
        interval={periodOf(query)}
        results={colored as FunnelTrendResult[]}
        annotations={notes}
        goalLines={goals(goalLines)}
        smooth={smooth}
        showValues={filter.showValuesOnSeries === true}
        trends={filter.showTrendLines === true}
        {...pick(funnelActors.trend)}
      />
    )
  }
  // PostHog can show the whole conversion as a line of text on dashboards.
  const hasSummary = around !== null && filter.showSummaryOnDashboards === true
  const funnel = (
    <FunnelChart
      {...chart}
      {...(hasSummary && height !== undefined && { height: height - 24 })}
      {...legend}
      results={colored as FunnelStepsResult}
      direction={layout === 'horizontal' ? 'down' : 'right'}
      reference={funnelStepReference === 'previous' ? 'previous' : 'first'}
      order={breakdownSorting ?? undefined}
      optional={optionalSteps(query)}
      {...pick(funnelActors.step)}
    />
  )
  if (!hasSummary) return funnel
  return (
    <>
      <FunnelSummary results={results as FunnelStepsResult} />
      {funnel}
    </>
  )
}

function FunnelSummary({ results }: { results: FunnelStepsResult }) {
  const lists = (Array.isArray(results[0]) ? results : [results]) as FunnelStep[][]
  const now = lists.filter((steps) => steps[0]?.compare_label !== 'previous')
  const sum = (count: (steps: FunnelStep[]) => number | undefined) => now.reduce((all, steps) => all + (count(steps) ?? 0), 0)
  const entered = sum((steps) => steps[0]?.count)
  const [only] = now
  const seconds = now.length === 1 ? only?.reduce((all, step) => all + (step.average_conversion_time ?? 0), 0) : undefined
  return (
    <p className="truncate text-muted">
      Total conversion: <span className="font-medium text-text">{formatShare(entered > 0 ? sum((steps) => steps.at(-1)?.count) / entered : 0)}</span>
      {seconds !== undefined && seconds > 0 && ` · ${formatDuration(seconds)} on average`}
    </p>
  )
}

function Trends({ query, results, title, height, toolbar = true, timezone, computedAt, lines = [], notes = [], onPick, legend: hasLegend }: PartProps) {
  const around = use(DashboardColors)
  const hasOwnTheme = useOwnColors() !== undefined
  const list = useMemo(() => {
    const all = results as TrendResult[]
    const slotsAround = around?.length ? (chosen: (number | undefined)[]) => fixedSlots(all, query.breakdownFilter, around, hasOwnTheme, chosen) : undefined
    return withoutOwnColors(withLooks(query, all, hasOwnTheme, slotsAround), query.breakdownFilter, around)
  }, [query, results, around, hasOwnTheme])
  const stored = useMemo(() => hiddenOf(query, list), [query, list])
  // What somebody hides here is for now, until other ones are stored as hidden.
  const [toggled, setToggled] = useState<{ from: string; keys: string[] } | null>(null)
  const from = stored.join()
  const hidden = toggled?.from === from ? toggled.keys : stored
  const legend = { ...(hasLegend === false && { legend: false }), hidden, onHiddenChange: (keys: string[]) => setToggled({ from, keys }) }
  const display = displayOf(query)
  const filter = query.trendsFilter ?? {}
  const format = formatOf(query)
  const { smooth, legendPosition } = drawnLike(filter)
  const chart = { title, toolbar, format, legendPosition, ...(height !== undefined && { height }) }
  const time = { timezone, ...(computedAt !== undefined && { computedAt }) }
  const choose = (point: TrendPoint) => {
    const actors = trendActors(query, point)
    if (actors) onPick?.(actors)
  }
  const click = onPick && { onPointClick: choose }
  const total = ({ aggregated_value, count }: TrendResult) => (aggregated_value === undefined ? count : aggregated_value)
  switch (display) {
    case 'BoldNumber':
    case 'Metric': {
      const index = list.findIndex(({ compare_label }) => compare_label !== 'previous')
      const now = list[index]
      const before = list.find(({ compare_label }) => compare_label === 'previous')
      if (!now) return <EmptyState title="No data for this period" />
      const isMetric = display === 'Metric'
      const summary = isMetric ? filter.metricSummary : undefined
      const shown = (result: TrendResult) => (summary === 'average' ? mean(result.data) : total(result))
      const [value, compared] =
        summary === 'latest' ? [now.data.at(-1) ?? null, { previous: now.data[0] ?? null, previousLabel: 'start of the period' }] : [shown(now), before && { previous: shown(before) }]
      // There is room for one value of a breakdown. PostHog shows the same one, and does not say so.
      const values = now.breakdown_value === undefined ? 1 : list.filter(({ compare_label }) => compare_label !== 'previous').length
      const number = (
        <SingleNumber
          {...chart}
          {...(values > 1 && height !== undefined && { height: height - 24 })}
          value={value}
          {...(!(isMetric && filter.metricShowChange === false) && compared)}
          {...(isMetric && { trend: now.data })}
          {...(onPick && {
            onClick: () => choose({ result: now, resultIndex: index, index: null, day: null, value: total(now) }),
          })}
        />
      )
      if (values === 1) return number
      return (
        <>
          {number}
          <p className="truncate text-muted" title={now.label}>
            Only {now.label}, the first of {values} values
          </p>
        </>
      )
    }
    case 'ActionsBarValue':
    case 'ActionsProportionBar':
      return <BarChart {...chart} {...click} {...legend} results={list} />
    case 'ActionsPie':
    case 'ActionsDonut':
      return <PieChart {...chart} {...click} {...legend} results={list} donut={display === 'ActionsDonut'} />
    case 'BoxPlot':
      return (
        <BoxPlot
          {...chart}
          {...time}
          results={results as BoxPlotResult[]}
          interval={periodOf(query)}
          outliers={filter.excludeBoxPlotOutliers === false}
        />
      )
    case 'CalendarHeatmap': {
      const week = (list[0] as { calendar_heatmap_data?: WeekResult } | undefined)?.calendar_heatmap_data
      return week ? <WeekHeatmap {...chart} result={week} /> : <EmptyState title="No data for this period" />
    }
    case 'TwoDimensionalHeatmap':
      return <PeriodHeatmap {...chart} {...time} {...click} results={list} interval={periodOf(query)} />
    case 'WorldMap':
      return <WorldMap {...chart} {...click} results={list} />
    case 'ActionsTable':
      return (
        <HeatTable
          title={title}
          toolbar={toolbar}
          {...(height !== undefined && { height })}
          name="Series"
          columns={[{ label: 'Total', format }]}
          scale="column"
          rows={list.map((result) => ({ label: nameOf(result, list), values: [total(result)] }))}
          {...(onPick && {
            onCellClick: ({ row, value }) => {
              const result = list[row]
              if (result) choose({ result, resultIndex: row, index: null, day: null, value })
            },
          })}
        />
      )
    default: {
      const isBars = display.includes('Bar')
      const isStacked = isStack(display)
      const names = { x: filter.xAxisLabel, y: filter.yAxisLabel }
      const range = { fromZero: filter.yAxisStartAtZero !== false, min: filter.yAxisMin, max: filter.yAxisMax }
      return (
        <TimeSeriesChart
          {...chart}
          {...click}
          {...legend}
          results={list}
          interval={periodOf(query)}
          timezone={timezone}
          {...(computedAt !== undefined && { computedAt })}
          display={isBars ? 'bar' : display === 'ActionsAreaGraph' ? 'area' : 'line'}
          stacked={isStacked}
          percent={isStacked && filter.showPercentStackView === true}
          log={filter.yAxisScaleType === 'log10'}
          goalLines={[...goals(filter.goalLines), ...(filter.showAlertThresholdLines === true ? lines : [])]}
          annotations={notes}
          smooth={smooth}
          showValues={filter.showValuesOnSeries === true}
          names={names}
          range={range}
          trends={filter.showTrendLines === true}
          confidence={filter.showConfidenceIntervals === true ? (filter.confidenceLevel ?? CONFIDENCE) : undefined}
          average={filter.showMovingAverage === true ? movingAverageOf(query) : undefined}
        />
      )
    }
  }
}

/** Every value of trends, as below the chart of a shared insight. */
function Numbers({ query, results, title }: PartProps) {
  const list = withLooks(query, results as TrendResult[])
  const days = list[0]?.days ?? []
  if (days.length === 0) return null
  const format = formatOf(query)
  return (
    <HeatTable
      title={`Numbers of ${title}`}
      toolbar={false}
      name="Series"
      columns={[{ label: 'Total', format, plain: true }, ...days.map((day) => ({ label: day.replace(/(:\d\d):00$/, '$1'), format, plain: true }))]}
      rows={list.map((result) => ({ label: nameOf(result, list), values: [result.aggregated_value ?? result.count, ...result.data] }))}
    />
  )
}

function mean(data: readonly (number | null)[]): number | null {
  const known = data.filter((value) => value !== null)
  return known.length > 0 ? known.reduce((sum, value) => sum + value, 0) / known.length : null
}

/** "order placed", with the value of the breakdown if there is one. */
function nameOf(result: TrendResult, all: TrendResult[]): string {
  const { custom_name, label, breakdown_value, compare_label, look } = result
  const several = new Set(all.map(({ order }) => order)).size > 1
  const broken = breakdown_value !== undefined && breakdown_value !== null
  const name = custom_name || label
  const text = look?.label ? look.label : broken ? [several && custom_name, breakdownLabel(breakdown_value)].filter(Boolean).join(' · ') : name
  return compare_label === 'previous' ? `${text} (previous)` : text
}

const show = (value: unknown): string =>
  value === null || value === undefined ? '–' : typeof value === 'string' ? value : JSON.stringify(value)

interface Row {
  index: number
  cells: unknown[]
}

/** Results of SQL and of kinds without a chart. */
function Rows({ results, columns, title }: Omit<InsightResultProps, 'query'>) {
  if (!Array.isArray(results)) return <EmptyState title="This kind of insight cannot be drawn yet" />
  const list: unknown[] = results
  const rows = list.map((row, index): Row => ({ index, cells: Array.isArray(row) ? row : [row] }))
  const names = columns?.length ? columns : (rows[0]?.cells ?? []).map((_, index) => `Column ${index + 1}`)
  return (
    <DataTable<Row>
      label={title}
      rows={rows}
      rowKey={({ index }) => index}
      empty={<EmptyState title="No rows" />}
      columns={names.map((header, column) => ({
        id: `${column}`,
        header,
        cell: ({ cells }) => <SqlCell value={cells[column]} />,
        sortValue: ({ cells }) => {
          const value = cells[column]
          return typeof value === 'number' || value === null ? value : show(value)
        },
        ...(typeof rows[0]?.cells[column] === 'number' && { align: 'right' as const }),
      }))}
    />
  )
}

