import { type ReactNode, use, useMemo } from 'react'

import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import type { QueryNode } from '@/api/query'
import {
  type Annotation,
  type AnnotationPlace,
  type AnnotationStyle,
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
  type PathsNode,
  PathsChart,
  PeriodHeatmap,
  PieChart,
  RetentionCurves,
  type RetentionResult,
  RetentionTable,
  SingleNumber,
  StackedBars,
  StickinessChart,
  type StickinessPoint,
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
  ChartIcons,
  formatDuration,
  formatShare,
  seriesKey,
  seriesLabels,
} from '@/charts'

import { SqlCell } from '@/features/sql/cell'
import { SqlChart, storedSql } from '@/features/sql/sql-chart'
import { SqlTable } from '@/features/sql/sql-table'

import { DashboardColors, fixedSlots, withFixedColors, withoutOwnColors } from './breakdown-colors'
import { breakdownIcons } from './breakdown-icons'
import { type Actors, funnelActors, lifecycleActors, pathActors, retentionActors, stickinessActors, trendActors } from './actors'
import { withFunnelColors, withStepColors } from './funnel-looks'
import { type HiddenSeries, useHiddenSeries } from './hidden'
import { isStacked as isStack, withLooks } from './looks'
import {
  CONFIDENCE,
  displayOf,
  drawnLike,
  type InsightQuery,
  isInsightQuery,
  movingAverageOf,
  optionalSteps,
  periodOf,
  PIE_OPTIONS,
  sourceOf,
  sumsProperty,
} from './query'
import { actorTitle, isActor } from './people-api'
import { withReadableNames } from './readable'
import { goalExtras } from './sql-extras'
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
  /** In place of what the insight says about its legend. */
  legend?: boolean | undefined
  /** Which series are hidden, if something else on the page shows that as well. */
  series?: HiddenSeries | undefined
  /** Draws the mark of notes below a period, also of one without any, to make them there. */
  noteSlot?: ((place: AnnotationPlace) => ReactNode) | undefined
  /** Someone has dragged over a chart over time: the first and the last period. */
  onZoom?: ((from: string, to: string) => void) | undefined
  /** More for a step of a funnel, by its place. */
  stepSlot?: ((step: number) => ReactNode) | undefined
  /** More for a page or an event of paths. */
  nodeSlot?: ((node: PathsNode) => ReactNode) | undefined
  /** Trends only: a table with every value below the chart. */
  detailed?: boolean | undefined
}

/**
 * Draws the result of an insight. Asks the server for nothing, so tiles, shared pages and the editor can
 * all use it. Uses the charts, so import it only in lazy pages.
 */
export function InsightResult({ query, results, ...props }: InsightResultProps) {
  const source = sourceOf(query)
  const named = useMemo(() => (isInsightQuery(source) ? withReadableNames(source, results) : results), [source, results])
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
      <ChartIcons value={breakdownIcons(source.breakdownFilter)}>
        <Chart query={source} results={named} hidesTotal={hidesTotal(query)} {...props} />
      </ChartIcons>
    </WithTheme>
  )
}

type PartProps = Omit<InsightResultProps, 'query'> & { query: InsightQuery; hidesTotal: boolean }

/** The total of a pie is an option of the node around the query. */
export function hidesTotal({ vizSpecificOptions }: QueryNode): boolean {
  const options = typeof vizSpecificOptions === 'object' && vizSpecificOptions !== null ? (vizSpecificOptions as Record<string, unknown>)[PIE_OPTIONS] : undefined
  return typeof options === 'object' && options !== null && 'hideAggregation' in options && options.hideAggregation === true
}

const NOTE_STYLES: readonly string[] = ['markers', 'lines', 'hover']
const styleOf = (style: unknown) => (typeof style === 'string' && NOTE_STYLES.includes(style) ? { annotationStyle: style as AnnotationStyle } : {})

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
  return (lines ?? []).map((line) => ({
    label: line.label,
    value: line.value,
    ...(line.displayIfCrossed !== undefined && { displayIfCrossed: line.displayIfCrossed }),
    ...goalExtras(line),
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
      const mean: 'weighted' | 'none' | 'simple' =
        meanRetentionCalculation === 'weighted' || meanRetentionCalculation === 'none' ? meanRetentionCalculation : 'simple'
      const shared = {
        ...chart,
        ...time,
        interval,
        results: list,
        reference: retentionReference === 'previous' ? ('previous' as const) : ('total' as const),
        mean,
        start: cohortLabelStartIndex ?? 0,
        ...(sumsProperty(query.retentionFilter) && { format: { kind: 'numeric' } as const }),
        ...pick(retentionActors(list)),
      }
      const curves = (
        <RetentionCurves
          {...shared}
          smooth={drawnLike(query.retentionFilter ?? {}).smooth}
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
      return <PathsChart {...chart} results={results as PathsLink[]} wholeAddresses={query.pathsFilter?.showFullUrls === true} nodeSlot={props.nodeSlot} {...pick(pathActors)} />
    case 'StickinessQuery':
      return <Stickiness {...props} />
    case 'LifecycleQuery': {
      const { toggledLifecycles: shown, showValuesOnSeries, showPercentagesOnSeries, stacked, showLegend } = query.lifecycleFilter ?? {}
      const list = (results as LifecycleResult[]).filter(({ status }) => !shown || shown.includes(status))
      return (
        <LifecycleChart
          {...chart}
          {...time}
          legendPosition={drawnLike(query.lifecycleFilter ?? {}).legendPosition}
          interval={interval}
          results={list}
          legend={props.legend ?? showLegend === true}
          showValues={showValuesOnSeries === true}
          showPercentages={showPercentagesOnSeries === true}
          stacked={stacked !== false}
          onZoom={props.onZoom}
          {...pick(lifecycleActors)}
        />
      )
    }
  }
}

function Stickiness({ query, results, title, height, toolbar = true, onPick, legend, series }: PartProps) {
  const hasOwnTheme = useOwnColors() !== undefined
  const filter = query.stickinessFilter ?? {}
  const list = useMemo(() => withLooks(query, results as StickinessResult[], hasOwnTheme), [query, results, hasOwnTheme])
  const own = useHiddenSeries(query, results)
  const display = filter.display ?? 'ActionsLineGraph'
  const chart = { title, toolbar, ...(height !== undefined && { height }) }
  const choose = (resultIndex: number, days: number, value: number) => {
    const result = list[resultIndex]
    if (result) onPick?.(stickinessActors(query, { result, resultIndex, days, value }))
  }
  if (display === 'ActionsTable') {
    const labels = seriesLabels(list)
    const icons = breakdownIcons(query.breakdownFilter)
    return (
      <HeatTable
        {...chart}
        name="Series"
        scale="row"
        columns={(list[0]?.days ?? []).map((days) => ({ label: `${days} ${query.interval ?? 'day'}${days === 1 ? '' : 's'}`, format: { kind: 'percentage', decimals: 1 } }))}
        rows={list.map((result, index) => ({
          label: `${labels[index]!}${result.compare_label === 'previous' ? ' (previous)' : ''}`,
          icon: icons?.(result.breakdown_value),
          values: result.data.map((value) => (result.count ? (value / result.count) * 100 : 0)),
        }))}
        {...(onPick && { onCellClick: ({ row, column }) => choose(row, list[row]?.days[column] ?? column + 1, list[row]?.data[column] ?? 0) })}
      />
    )
  }
  return (
    <StickinessChart
      {...chart}
      {...(series ?? own)}
      {...drawnLike(filter)}
      legend={legend ?? filter.showLegend === true}
      interval={periodOf(query)}
      results={list}
      cumulative={filter.computedAs === 'cumulative'}
      display={display.includes('Bar') ? 'bar' : display === 'ActionsAreaGraph' ? 'area' : 'line'}
      stacked={isStack(display)}
      showValues={filter.showValuesOnSeries === true}
      {...(onPick && { onPointClick: ({ resultIndex, days, value }: StickinessPoint) => choose(resultIndex, days, value) })}
    />
  )
}

function Funnel({ query, results, title, height, toolbar = true, timezone, computedAt, notes = [], onPick, legend: hasLegend, series, noteSlot, onZoom, stepSlot }: PartProps) {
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
  const own = useHiddenSeries(query, results)
  const legend = { ...(series ?? own), legend: hasLegend ?? filter.showLegend === true }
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
        {...styleOf(filter.annotationsStyle)}
        annotationSlot={noteSlot}
        onZoom={onZoom}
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
      stepSlot={stepSlot}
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

function Trends({ query, results, title, height, toolbar = true, timezone, computedAt, lines = [], notes = [], onPick, legend: hasLegend, series, noteSlot, onZoom, hidesTotal }: PartProps) {
  const around = use(DashboardColors)
  const hasOwnTheme = useOwnColors() !== undefined
  const list = useMemo(() => {
    const all = results as TrendResult[]
    const slotsAround = around?.length ? (chosen: (number | undefined)[]) => fixedSlots(all, query.breakdownFilter, around, hasOwnTheme, chosen) : undefined
    return withoutOwnColors(withLooks(query, all, hasOwnTheme, slotsAround), query.breakdownFilter, around)
  }, [query, results, around, hasOwnTheme])
  const own = useHiddenSeries(query, list)
  const display = displayOf(query)
  const filter = query.trendsFilter ?? {}
  const showsLegend = hasLegend ?? filter.showLegend === true
  const legend = { ...(series ?? own), legend: showsLegend }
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
    case 'ActionsProportionBar':
      return <StackedBars {...chart} {...click} {...legend} results={list} percent />
    case 'ActionsBarValue':
      if (filter.stackBreakdownValues === true && list.some(({ breakdown_value }) => breakdown_value !== undefined && breakdown_value !== null)) {
        return <StackedBars {...chart} {...click} {...legend} results={list} />
      }
      return <BarChart {...chart} {...click} {...legend} results={list} />
    case 'ActionsPie':
    case 'ActionsDonut':
      return (
        <PieChart
          {...chart}
          {...click}
          {...legend}
          results={list}
          donut={display === 'ActionsDonut'}
          // Without a legend nothing else would say what the slices are.
          names={filter.showLabelsOnSeries ?? !showsLegend}
          total={!hidesTotal}
          showValues={filter.showValuesOnSeries === true}
        />
      )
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
    case 'ActionsTable': {
      const now = list.flatMap((result, index) => (result.compare_label === 'previous' ? [] : [{ result, index, before: list.find((other) => other.compare_label === 'previous' && seriesKey(other) === seriesKey(result)) }]))
      const sum = now.reduce((all, { result }) => all + (total(result) ?? 0), 0)
      const isCompared = now.some(({ before }) => before !== undefined)
      const icons = breakdownIcons(query.breakdownFilter)
      return (
        <HeatTable
          title={title}
          toolbar={toolbar}
          {...(height !== undefined && { height })}
          name="Series"
          columns={[
            { label: 'Total', format },
            { label: '% of total', format: { kind: 'percentage', decimals: 1 }, plain: true },
            ...(isCompared ? [{ label: 'Previous total', format, plain: true }] : []),
          ]}
          scale="column"
          rows={now.map(({ result, before }) => {
            const value = total(result) ?? null
            return {
              label: nameOf(result, list),
              icon: icons?.(result.breakdown_value),
              values: [value, sum > 0 && value !== null ? (value / sum) * 100 : null, ...(isCompared ? [before ? (total(before) ?? null) : null] : [])],
            }
          })}
          {...(onPick && {
            onCellClick: ({ row, column, value }) => {
              const found = now[row]
              const result = column === 2 ? found?.before : found?.result
              if (found && result) choose({ result, resultIndex: list.indexOf(result), index: null, day: null, value })
            },
          })}
        />
      )
    }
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
          {...styleOf(filter.annotationsStyle)}
          annotationSlot={noteSlot}
          onZoom={onZoom}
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
  const icons = breakdownIcons(query.breakdownFilter)
  return (
    <HeatTable
      title={`Numbers of ${title}`}
      toolbar={false}
      name="Series"
      columns={[{ label: 'Total', format, plain: true }, ...days.map((day) => ({ label: day.replace(/(:\d\d):00$/, '$1'), format, plain: true }))]}
      rows={list.map((result) => ({ label: nameOf(result, list), icon: icons?.(result.breakdown_value), values: [result.aggregated_value ?? result.count, ...result.data] }))}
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
        cell: ({ cells }) => (isActor(cells[column]) ? actorTitle(cells[column]) : <SqlCell value={cells[column]} />),
        sortValue: ({ cells }) => {
          const value = cells[column]
          return typeof value === 'number' || value === null ? value : show(value)
        },
        ...(typeof rows[0]?.cells[column] === 'number' && { align: 'right' as const }),
      }))}
    />
  )
}

