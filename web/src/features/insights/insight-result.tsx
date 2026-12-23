import { useMemo, useState } from 'react'

import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import type { QueryNode } from '@/api/query'
import {
  type Annotation,
  BarChart,
  BoxPlot,
  type BoxPlotResult,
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
} from '@/charts'

import { SqlCell } from '@/features/sql/cell'
import { SqlChart, storedSql } from '@/features/sql/sql-chart'
import { SqlTable } from '@/features/sql/sql-table'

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
  return <Chart query={source} results={results} {...props} />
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
  const { query, results, title, height, toolbar = true, timezone, computedAt, onPick } = props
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
      return <Trends {...props} />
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
      return display === 'ActionsLineGraph' ? (
        <RetentionCurves
          {...shared}
          goalLines={goals(goalLines)}
          period={selectedInterval ?? undefined}
          withAverage={showMeanLine === true}
          trends={showTrendLines === true}
        />
      ) : (
        <RetentionTable {...shared} />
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
  const filter = useMemo(() => query.funnelsFilter ?? {}, [query])
  const { funnelVizType, layout, funnelStepReference, goalLines, breakdownSorting } = filter
  const colored = useMemo(() => {
    if (funnelVizType === 'time_to_convert') return []
    return funnelVizType === 'trends' ? withFunnelColors(filter, results as FunnelTrendResult[]) : withStepColors(filter, results as FunnelStepsResult)
  }, [filter, funnelVizType, results])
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
  return (
    <FunnelChart
      {...chart}
      {...legend}
      results={colored as FunnelStepsResult}
      direction={layout === 'horizontal' ? 'down' : 'right'}
      reference={funnelStepReference === 'previous' ? 'previous' : 'first'}
      order={breakdownSorting ?? undefined}
      optional={optionalSteps(query)}
      {...pick(funnelActors.step)}
    />
  )
}

function Trends({ query, results, title, height, toolbar = true, timezone, computedAt, lines = [], notes = [], onPick }: PartProps) {
  const list = useMemo(() => withLooks(query, results as TrendResult[]), [query, results])
  const stored = useMemo(() => hiddenOf(query, list), [query, list])
  // What somebody hides here is for now, until other ones are stored as hidden.
  const [toggled, setToggled] = useState<{ from: string; keys: string[] } | null>(null)
  const from = stored.join()
  const hidden = toggled?.from === from ? toggled.keys : stored
  const legend = { hidden, onHiddenChange: (keys: string[]) => setToggled({ from, keys }) }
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

