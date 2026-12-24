import type { QueryNode } from '@/api/query'
import { isComplete, type PropertyFilter } from '@/components/property-filter/filter'
import { completeGroups, type FilterGroup, toGroups } from '@/components/property-filter/groups'
import { type BreakdownFilter, breakdownsOf, cohortsOf, withBreakdowns } from '@/components/series/breakdown'
import { completeSeries, entityName, isEditableSeries, isMeasured, isSeriesComplete, seriesName, type SeriesNode, withMath } from '@/components/series/series'
import { eventLabel } from '@/lib/labels'

/**
 * Queries of insights, in the format in which PostHog stores them. Everything that this app does not
 * know stays in them.
 */
export const KINDS = [
  { kind: 'TrendsQuery', type: 'TRENDS', label: 'Trends', hint: 'How often something happens over time.' },
  { kind: 'FunnelsQuery', type: 'FUNNELS', label: 'Funnels', hint: 'How many people get from step to step.' },
  { kind: 'RetentionQuery', type: 'RETENTION', label: 'Retention', hint: 'How many people come back.' },
  { kind: 'PathsQuery', type: 'PATHS', label: 'Paths', hint: 'The ways that people take through pages and events.' },
  { kind: 'StickinessQuery', type: 'STICKINESS', label: 'Stickiness', hint: 'On how many days people do something.' },
  { kind: 'LifecycleQuery', type: 'LIFECYCLE', label: 'Lifecycle', hint: 'New, returning, resurrecting and dormant people.' },
] as const

export type InsightKind = (typeof KINDS)[number]['kind']
export type InsightType = (typeof KINDS)[number]['type'] | 'SQL' | 'JSON'

export type QueryInterval = 'minute' | 'hour' | 'day' | 'week' | 'month'

export interface GoalLine {
  label: string
  value: number
  displayIfCrossed?: boolean | undefined
}

export interface FormulaNode {
  formula: string
  custom_name?: string | undefined
}

/** How a chart is drawn, in the filter of each kind of insight. */
export interface DrawnFilter {
  showLegend?: boolean | undefined
  /** Only with `showLegend`. */
  legendPosition?: string | undefined
  chartStyle?: { curve?: string | undefined; [key: string]: unknown } | null | undefined
}

/** The part of the node around the query that has the total of a pie. */
export const PIE_OPTIONS = 'ActionsPie'

export const LEGEND_PLACES = ['top', 'bottom', 'left', 'right'] as const

/** What a chart gets of these. PostHog only looks at the place of a legend that is switched on. */
export function drawnLike({ showLegend, legendPosition, chartStyle }: DrawnFilter) {
  const place = LEGEND_PLACES.find((one) => one === legendPosition)
  // PostHog draws curves unless somebody chose straight lines.
  return { smooth: chartStyle?.curve !== 'linear', ...(showLegend === true && place && { legendPosition: place }) }
}

export interface TrendsFilter extends DrawnFilter {
  display?: string | undefined
  formula?: string | undefined
  formulas?: string[] | undefined
  formulaNodes?: FormulaNode[] | undefined
  smoothingIntervals?: number | undefined
  /** `markers`, `lines` or `hover`. */
  annotationsStyle?: string | undefined
  /** What the table below sums up: `total`, `average` or `median`. */
  detailedResultsAggregationType?: string | undefined
  /** Names of the slices of a pie. */
  showLabelsOnSeries?: boolean | undefined
  /** The values of a breakdown on top of each other in a ranking. */
  stackBreakdownValues?: boolean | undefined
  excludeBoxPlotOutliers?: boolean | undefined
  aggregationAxisFormat?: string | undefined
  aggregationAxisPrefix?: string | undefined
  aggregationAxisPostfix?: string | undefined
  decimalPlaces?: number | undefined
  minDecimalPlaces?: number | undefined
  xAxisLabel?: string | undefined
  yAxisLabel?: string | undefined
  showValuesOnSeries?: boolean | undefined
  /** Default true. */
  yAxisStartAtZero?: boolean | undefined
  yAxisMin?: number | undefined
  yAxisMax?: number | undefined
  showMultipleYAxes?: boolean | undefined
  showTrendLines?: boolean | undefined
  showMovingAverage?: boolean | undefined
  showConfidenceIntervals?: boolean | undefined
  /** Percent. */
  confidenceLevel?: number | undefined
  /** The limits of the alerts on the insight. */
  showAlertThresholdLines?: boolean | undefined
  /** Default true. */
  showAnnotations?: boolean | undefined
  /** Only those of one level. */
  annotationsScope?: string | undefined
  movingAverageIntervals?: number | undefined
  metricSummary?: string | undefined
  /** Default true. */
  metricShowChange?: boolean | undefined
  resultCustomizationBy?: string | undefined
  showPercentStackView?: boolean | undefined
  yAxisScaleType?: string | undefined
  goalLines?: GoalLine[] | undefined
  [key: string]: unknown
}

export type Exclusion = SeriesNode & { funnelFromStep: number; funnelToStep: number }

export interface FunnelsFilter extends DrawnFilter {
  /** Default true. */
  showAnnotations?: boolean | undefined
  /** Only those of one level. */
  annotationsScope?: string | undefined
  funnelVizType?: string | undefined
  funnelOrderType?: string | undefined
  funnelWindowInterval?: number | undefined
  funnelWindowIntervalUnit?: string | undefined
  funnelStepReference?: string | undefined
  layout?: string | undefined
  /** A line of text with the total conversion, only on dashboards. */
  showSummaryOnDashboards?: boolean | undefined
  exclusions?: Exclusion[] | undefined
  breakdownAttributionType?: string | undefined
  breakdownAttributionValue?: number | undefined
  funnelFromStep?: number | undefined
  funnelToStep?: number | undefined
  /** SQL for what is counted instead of persons, such as sessions. */
  funnelAggregateByHogQL?: string | null | undefined
  binCount?: number | string | undefined
  goalLines?: GoalLine[] | undefined
  /** A column of PostHog's table, such as `-total_conversion`. */
  breakdownSorting?: string | null | undefined
  showValuesOnSeries?: boolean | undefined
  showTrendLines?: boolean | undefined
  /** Values of the breakdown that are hidden, by their name. */
  hiddenLegendBreakdowns?: string[] | undefined
  /** Leaves out periods in which people can still convert. */
  hideIncompleteConversionWindowPeriods?: boolean | undefined
  [key: string]: unknown
}

export interface RetentionEntity {
  /** Name of an event or id of an action. `null` is every event. */
  id?: string | number | null | undefined
  type?: string | undefined
  name?: string | null | undefined
  properties?: PropertyFilter[] | undefined
  [key: string]: unknown
}

export interface RetentionFilter extends Pick<DrawnFilter, 'chartStyle'> {
  period?: string | undefined
  totalIntervals?: number | undefined
  retentionType?: string | undefined
  retentionReference?: string | undefined
  meanRetentionCalculation?: string | undefined
  targetEntity?: RetentionEntity | undefined
  returningEntity?: RetentionEntity | undefined
  display?: string | undefined
  /** `table_only` (as without it), `graph_only` or `all`. */
  dashboardDisplay?: string | undefined
  cumulative?: boolean | undefined
  /** Without them, one period is as long as the others. */
  retentionCustomBrackets?: number[] | null | undefined
  minimumOccurrences?: number | null | undefined
  timeWindowMode?: string | null | undefined
  /** `sum` or `avg` of a property instead of people. */
  aggregationType?: string | null | undefined
  aggregationProperty?: string | null | undefined
  aggregationPropertyType?: string | null | undefined
  goalLines?: GoalLine[] | undefined
  /** The number of the first period. */
  cohortLabelStartIndex?: number | undefined
  /** The one period that the lines show. */
  selectedInterval?: number | null | undefined
  showMeanLine?: boolean | undefined
  showTrendLines?: boolean | undefined
  [key: string]: unknown
}

export interface PathsFilter {
  includeEventTypes?: string[] | undefined
  startPoint?: string | undefined
  endPoint?: string | undefined
  stepLimit?: number | undefined
  edgeLimit?: number | undefined
  /** Ways of fewer or of more people are left out. */
  minEdgeWeight?: number | undefined
  maxEdgeWeight?: number | undefined
  excludeEvents?: string[] | undefined
  pathGroupings?: string[] | undefined
  pathsHogQLExpression?: string | undefined
  /** Applies the rules of the project for addresses. */
  pathReplacements?: boolean | null | undefined
  /** Only changes how steps are written. */
  showFullUrls?: boolean | undefined
  /** Rules of this insight. */
  localPathCleaningFilters?: { regex?: string; alias?: string }[] | null | undefined
  stripQueryString?: boolean | null | undefined
  [key: string]: unknown
}

/** Looks only at the people of a funnel, before, after or between its steps. */
export interface FunnelPathsFilter {
  funnelPathType?: string | null | undefined
  funnelSource: InsightQuery
  /** From 1. A negative one means those who got lost before it. */
  funnelStep?: number | null | undefined
  [key: string]: unknown
}

export interface StickinessFilter extends DrawnFilter {
  display?: string | undefined
  computedAs?: string | undefined
  stickinessCriteria?: { operator: string; value: number } | undefined
  showValuesOnSeries?: boolean | undefined
  showMultipleYAxes?: boolean | undefined
  [key: string]: unknown
}

export interface LifecycleFilter extends DrawnFilter {
  showValuesOnSeries?: boolean | undefined
  showPercentagesOnSeries?: boolean | undefined
  /** Default true. */
  stacked?: boolean | undefined
  toggledLifecycles?: string[] | undefined
  [key: string]: unknown
}

export interface InsightDates {
  date_from?: string | null | undefined
  date_to?: string | null | undefined
  /** Exactly from and to these times, instead of whole days. */
  explicitDate?: boolean | null | undefined
  excludeIncompletePeriods?: boolean | null | undefined
  /** 1 is Monday. Without it, all count. */
  daysOfWeek?: number[] | null | undefined
  [key: string]: unknown
}

export interface InsightQuery extends QueryNode {
  kind: InsightKind
  series?: SeriesNode[] | undefined
  interval?: QueryInterval | undefined
  dateRange?: InsightDates | null | undefined
  properties?: PropertyFilter[] | { type?: 'AND' | 'OR'; values?: (PropertyFilter | FilterGroup)[] } | null | undefined
  filterTestAccounts?: boolean | undefined
  aggregation_group_type_index?: number | null | undefined
  samplingFactor?: number | null | undefined
  breakdownFilter?: BreakdownFilter | null | undefined
  compareFilter?: { compare?: boolean | undefined; compare_to?: string | undefined } | null | undefined
  trendsFilter?: TrendsFilter | undefined
  funnelsFilter?: FunnelsFilter | undefined
  retentionFilter?: RetentionFilter | undefined
  pathsFilter?: PathsFilter | undefined
  funnelPathsFilter?: FunnelPathsFilter | null | undefined
  stickinessFilter?: StickinessFilter | undefined
  lifecycleFilter?: LifecycleFilter | undefined
}

/** The server knows optional steps only in a funnel of steps that has an order. */
export const canBeOptional = ({ funnelVizType, funnelOrderType }: FunnelsFilter): boolean =>
  (funnelVizType ?? 'steps') === 'steps' && funnelOrderType !== 'unordered'

export const isOptional = (node: SeriesNode) => 'optionalInFunnel' in node && node.optionalInFunnel === true

/** A step that people can leave out, or must do. */
export function withOptional(node: SeriesNode, optional: boolean): SeriesNode {
  const { optionalInFunnel: _before, ...rest } = node as SeriesNode & { optionalInFunnel?: unknown }
  return (optional ? { ...rest, optionalInFunnel: true } : rest) as SeriesNode
}

/** Places of the steps that people can leave out. */
export function optionalSteps({ series = [], funnelsFilter = {} }: InsightQuery): number[] {
  if (!canBeOptional(funnelsFilter)) return []
  return series.flatMap((node, index) => (isOptional(node) ? [index] : []))
}

/** Whether retention adds up a property. Without one, the server counts people. */
export const sumsProperty = ({ aggregationType, aggregationProperty }: RetentionFilter = {}): boolean =>
  (aggregationType === 'sum' || aggregationType === 'avg') && Boolean(aggregationProperty)

export const isInsightQuery = (query: QueryNode | null | undefined): query is InsightQuery =>
  KINDS.some(({ kind }) => kind === query?.kind)

/** Drops what is `undefined`, as JSON does. */
export function without<T extends object>(value: T): T {
  return Object.fromEntries(Object.entries(value).filter(([, item]) => item !== undefined)) as T
}

/** A stored query is the query itself inside a node that says how to show it. */
export function sourceOf(stored: QueryNode): QueryNode {
  const { source } = stored
  const wraps = ['InsightVizNode', 'DataTableNode', 'DataVisualizationNode'].includes(stored.kind)
  return wraps && typeof source === 'object' && source !== null && 'kind' in source ? (source as QueryNode) : stored
}

/** The same node around another query. */
export function withSource(stored: QueryNode | null, source: QueryNode): QueryNode {
  if (stored && sourceOf(stored) !== stored) return { ...stored, source }
  return isInsightQuery(source) ? { kind: 'InsightVizNode', source } : source
}

export function typeOf(stored: QueryNode | null): InsightType {
  const source = stored && sourceOf(stored)
  if (source?.kind === 'HogQLQuery') return 'SQL'
  return KINDS.find(({ kind }) => kind === source?.kind)?.type ?? 'JSON'
}

export const typeLabel = (type: InsightType): string =>
  type === 'SQL' ? 'SQL' : (KINDS.find((item) => item.type === type)?.label ?? 'Other')

/** The usual event of a project: a visit to a page, or to a screen of an app. `null` is any event. */
export type UsualEvent = '$pageview' | '$screen' | null

const nodeOf = (event: UsualEvent): SeriesNode => ({ kind: 'EventsNode', event, name: event ?? 'All events' })
const VISIT: RetentionEntity = { id: '$pageview', name: '$pageview', type: 'events' }

/** What a new insight starts with. `withoutTests` is the usual of the project. */
export const newQuery = (kind: InsightKind, withoutTests: boolean, event: UsualEvent = '$pageview'): InsightQuery => ({
  ...defaultQuery(kind, event),
  ...(withoutTests && { filterTestAccounts: true }),
})

/** Without dates it is the last 7 days, as in PostHog. */
export function defaultQuery(kind: InsightKind, event: UsualEvent = '$pageview'): InsightQuery {
  const PAGEVIEW = nodeOf(event)
  const VISIT: RetentionEntity = { id: event, name: event ?? 'All events', type: 'events' }
  switch (kind) {
    case 'TrendsQuery':
      return { kind, series: [PAGEVIEW], interval: 'day', dateRange: { date_from: '-7d' }, trendsFilter: { display: 'ActionsLineGraph' } }
    case 'FunnelsQuery':
      return { kind, series: [PAGEVIEW], dateRange: { date_from: '-7d' }, funnelsFilter: { funnelVizType: 'steps' } }
    case 'RetentionQuery':
      return {
        kind,
        dateRange: { date_from: '-7d' },
        retentionFilter: {
          period: 'Day',
          totalIntervals: 8,
          retentionType: 'retention_first_time',
          targetEntity: VISIT,
          returningEntity: VISIT,
        },
      }
    case 'PathsQuery':
      return { kind, dateRange: { date_from: '-7d' }, pathsFilter: { includeEventTypes: [event ?? 'custom_event'], stepLimit: 5, edgeLimit: 50, pathReplacements: true, showFullUrls: true } }
    case 'StickinessQuery':
      return { kind, series: [{ ...PAGEVIEW, math: 'dau' }], interval: 'day', stickinessFilter: {} }
    case 'LifecycleQuery':
      return { kind, series: [PAGEVIEW], interval: 'day', lifecycleFilter: {} }
  }
}

/** Looks that several kinds have. */
const SHARED_LOOKS = ['showLegend', 'legendPosition', 'showValuesOnSeries', 'chartStyle', 'goalLines', 'showTrendLines'] as const
const FILTER_OF: Record<InsightKind, 'trendsFilter' | 'funnelsFilter' | 'retentionFilter' | 'pathsFilter' | 'stickinessFilter' | 'lifecycleFilter'> = {
  TrendsQuery: 'trendsFilter',
  FunnelsQuery: 'funnelsFilter',
  RetentionQuery: 'retentionFilter',
  PathsQuery: 'pathsFilter',
  StickinessQuery: 'stickinessFilter',
  LifecycleQuery: 'lifecycleFilter',
}
const LOOKS_OF: Record<InsightKind, readonly (typeof SHARED_LOOKS)[number][]> = {
  TrendsQuery: SHARED_LOOKS,
  FunnelsQuery: SHARED_LOOKS,
  RetentionQuery: ['goalLines', 'showTrendLines', 'chartStyle'],
  PathsQuery: [],
  StickinessQuery: ['showLegend', 'legendPosition', 'showValuesOnSeries', 'chartStyle'],
  LifecycleQuery: ['showLegend', 'legendPosition', 'showValuesOnSeries'],
}

/** The breakdown as far as the kind has one: funnels and retention take one property, and retention only some. */
function fitBreakdown(filter: BreakdownFilter | null | undefined, kind: InsightKind): BreakdownFilter | undefined {
  if (!filter || !['TrendsQuery', 'FunnelsQuery', 'RetentionQuery'].includes(kind)) return undefined
  if (kind === 'TrendsQuery') return filter
  const one = cohortsOf(filter).length > 0 ? filter : withBreakdowns(filter, breakdownsOf(filter).slice(0, 1), true)
  const type = one.breakdown_type ?? one.breakdowns?.[0]?.type ?? 'event'
  return kind === 'FunnelsQuery' || type === 'event' || type === 'person' ? one : undefined
}

/**
 * Another kind of insight with what both have: events, dates, filters, interval, breakdown, comparison, kind of
 * group and looks. `before` is how that kind was when somebody left it, for all that this one does not have.
 */
export function switchKind(query: InsightQuery, kind: InsightKind, before?: InsightQuery): InsightQuery {
  const next = before ? { ...before } : defaultQuery(kind)
  for (const key of ['dateRange', 'properties', 'filterTestAccounts', 'samplingFactor', 'aggregation_group_type_index', 'dataColorTheme'] as const) {
    if (query[key] !== undefined) (next as QueryNode)[key] = query[key]
    else if (before) delete (next as QueryNode)[key]
  }
  const hasPeriods = kind !== 'RetentionQuery' && kind !== 'PathsQuery'
  if (hasPeriods && query.interval) next.interval = query.interval === 'minute' && kind !== 'TrendsQuery' ? 'hour' : query.interval
  const breakdown = fitBreakdown(query.breakdownFilter, kind)
  if (breakdown && Object.keys(breakdown).length > 0) next.breakdownFilter = breakdown
  if (query.compareFilter && ['TrendsQuery', 'FunnelsQuery', 'StickinessQuery'].includes(kind)) next.compareFilter = query.compareFilter
  const from = (query[FILTER_OF[query.kind]] ?? {}) as Record<string, unknown>
  const looks = LOOKS_OF[kind].filter((key) => LOOKS_OF[query.kind].includes(key) && from[key] !== undefined)
  if (looks.length > 0) (next as QueryNode)[FILTER_OF[kind]] = { ...next[FILTER_OF[kind]], ...Object.fromEntries(looks.map((key) => [key, from[key]])) }
  return withSeriesOf(query, next, before)
}

/** Paths have no series, so those of the kind before stay. */
function withSeriesOf(query: InsightQuery, next: InsightQuery, before: InsightQuery | undefined): InsightQuery {
  const { kind } = next
  const target = query.retentionFilter?.targetEntity
  const series = query.series ?? (target ? [seriesOfEntity(target)] : undefined)
  const [first] = series ?? []
  if (kind === 'RetentionQuery') {
    if (first && isEditableSeries(first)) {
      const entity = entityOfSeries(first)
      const last = series?.at(-1)
      const isNew = JSON.stringify(before?.retentionFilter?.targetEntity) !== JSON.stringify(entity)
      // From a funnel: who did the first step, and came back to do the last one.
      const returning = query.kind === 'FunnelsQuery' && last && isEditableSeries(last) ? entityOfSeries(last) : entity
      if (isNew) next.retentionFilter = { ...next.retentionFilter, targetEntity: entity, returningEntity: returning }
    }
    return next
  }
  if (!series || !next.series) return next
  // One event does not take the other steps away that a funnel had.
  if (before?.series && series.length === 1 && before.series.length > 1 && sameEntity(series[0], before.series[0])) return next
  next.series = (kind === 'LifecycleQuery' ? series.slice(0, 1) : series).map((node) => fitMath(node, kind))
  return next
}

const sameEntity = (a: SeriesNode | undefined, b: SeriesNode | undefined) => a !== undefined && b !== undefined && entityName(a) === entityName(b)

/** What is counted has other names in each kind. */
function fitMath(node: SeriesNode, kind: InsightKind): SeriesNode {
  if (!isMeasured(node)) return node
  const keeps = kind === 'TrendsQuery' && !node.math?.startsWith('first_time_for_user_with')
  if (keeps) return node
  return withMath(node, kind === 'StickinessQuery' ? 'dau' : 'total')
}

export function seriesOfEntity(entity: RetentionEntity): SeriesNode {
  const shared = entity.properties ? { properties: entity.properties } : {}
  return entity.type === 'actions'
    ? { kind: 'ActionsNode', id: Number(entity.id), ...(entity.name && { name: entity.name }), ...shared }
    : { kind: 'EventsNode', event: entity.id === null || entity.id === undefined ? null : String(entity.id), ...shared }
}

export function entityOfSeries(node: SeriesNode): RetentionEntity {
  if (!isEditableSeries(node)) return VISIT
  const shared = node.properties?.length ? { properties: node.properties } : {}
  return node.kind === 'ActionsNode'
    ? { id: node.id, name: node.name ?? null, type: 'actions', ...shared }
    : { id: node.event, name: node.event, type: 'events', ...shared }
}

export const DISPLAYS = [
  { value: 'ActionsLineGraph', label: 'Line chart', group: 'time', hint: 'Changes over time as lines.' },
  { value: 'ActionsLineGraphCumulative', label: 'Line chart (cumulative)', group: 'time', hint: 'What has added up so far.' },
  { value: 'ActionsAreaGraph', label: 'Area chart', group: 'time', hint: 'Lines on top of each other, filled below.' },
  { value: 'ActionsBar', label: 'Stacked bar chart', group: 'time', hint: 'One bar for each period, with the series on top of each other.' },
  { value: 'ActionsUnstackedBar', label: 'Bar chart', group: 'time', hint: 'The series beside each other in each period.' },
  { value: 'SlopeGraph', label: 'Slope chart', group: 'time', hint: 'Only the first and the last period.' },
  { value: 'BoldNumber', label: 'Number', group: 'total', hint: 'One big number for the whole time.' },
  { value: 'Metric', label: 'Metric', group: 'time', hint: 'A number with a small line of how it changed.' },
  { value: 'ActionsPie', label: 'Pie chart', group: 'total', hint: 'Parts of the whole.' },
  { value: 'ActionsDonut', label: 'Donut chart', group: 'total', hint: 'Parts of the whole, with the total in the middle.' },
  { value: 'ActionsBarValue', label: 'Bar chart (totals)', group: 'total', hint: 'Totals of the whole time, the largest first.' },
  { value: 'ActionsTable', label: 'Table', group: 'total', hint: 'Totals as rows.' },
  { value: 'WorldMap', label: 'World map', group: 'total', hint: 'Totals by country.' },
  { value: 'BoxPlot', label: 'Box plot', group: 'time', hint: 'How a number is spread in each period.' },
  { value: 'CalendarHeatmap', label: 'Calendar heatmap', group: 'total', hint: 'Which days of the week and hours have most.' },
  { value: 'TwoDimensionalHeatmap', label: '2D heatmap', group: 'time', hint: 'Every series and period as a coloured cell.' },
] as const

export const displayOf = (query: InsightQuery): string => query.trendsFilter?.display || 'ActionsLineGraph'

/** One value for the whole range, so no interval is needed. */
export const isTotal = (display: string): boolean =>
  DISPLAYS.some(({ value, group }) => value === display && group === 'total') || display === 'ActionsProportionBar'

/** A map needs countries. */
export function withDisplay(query: InsightQuery, display: string): InsightQuery {
  const next: InsightQuery = { ...query, trendsFilter: { ...query.trendsFilter, display } }
  if (display !== 'WorldMap') return next
  return { ...next, breakdownFilter: { breakdown: '$geoip_country_code', breakdown_type: 'person' }, series: query.series?.slice(0, 1) }
}

/** The formulas of any of the three stored forms. */
export function formulasOf({ formula, formulas, formulaNodes }: TrendsFilter): FormulaNode[] {
  if (formulaNodes?.length) return formulaNodes
  if (formulas?.length) return formulas.map((item) => ({ formula: item }))
  return formula ? [{ formula }] : []
}

export function withFormulas({ formula: _one, formulas: _many, ...filter }: TrendsFilter, nodes: FormulaNode[]): TrendsFilter {
  return without({ ...filter, formulaNodes: nodes.length > 0 ? nodes : undefined })
}

/** Percent, when nobody chose another one. */
export const CONFIDENCE = 95

/** Periods of a moving average when nobody chose a number, as in PostHog. */
const MOVING_AVERAGE: Record<string, number> = { second: 300, minute: 10, hour: 6, day: 7, week: 4, month: 3, quarter: 4, year: 3 }

export const movingAverageOf = ({ trendsFilter, interval }: InsightQuery): number =>
  trendsFilter?.movingAverageIntervals || (MOVING_AVERAGE[interval ?? 'day'] ?? 7)

/** Only change how a result is drawn, so changing them must not calculate again. */
const DRAWING: Record<string, readonly string[]> = {
  trendsFilter: [
    'aggregationAxisFormat',
    'aggregationAxisPrefix',
    'aggregationAxisPostfix',
    'decimalPlaces',
    'showPercentStackView',
    'yAxisScaleType',
    'goalLines',
    'showLegend',
    'showValuesOnSeries',
    'minDecimalPlaces',
    'xAxisLabel',
    'yAxisLabel',
    'yAxisStartAtZero',
    'yAxisMin',
    'yAxisMax',
    'showMultipleYAxes',
    'showTrendLines',
    'showMovingAverage',
    'showConfidenceIntervals',
    'confidenceLevel',
    'showAlertThresholdLines',
    'showAnnotations',
    'annotationsScope',
    'legendPosition',
    'chartStyle',
    'movingAverageIntervals',
    'metricSummary',
    'metricShowChange',
    'resultCustomizationBy',
    'resultCustomizations',
    'annotationsStyle',
    'detailedResultsAggregationType',
    'showLabelsOnSeries',
    'stackBreakdownValues',
    'excludeBoxPlotOutliers',
  ],
  funnelsFilter: [
    'layout',
    'funnelStepReference',
    'goalLines',
    'breakdownSorting',
    'resultCustomizations',
    'hiddenLegendBreakdowns',
    'showValuesOnSeries',
    'showTrendLines',
    'showAnnotations',
    'annotationsScope',
    'showLegend',
    'legendPosition',
    'chartStyle',
    'showSummaryOnDashboards',
  ],
  retentionFilter: [
    'display',
    'dashboardDisplay',
    'chartStyle',
    'retentionReference',
    'meanRetentionCalculation',
    'goalLines',
    'cohortLabelStartIndex',
    'selectedInterval',
    'showMeanLine',
    'showTrendLines',
  ],
  pathsFilter: ['showFullUrls'],
  stickinessFilter: ['display', 'showValuesOnSeries', 'showMultipleYAxes', 'resultCustomizationBy', 'resultCustomizations', 'showLegend', 'legendPosition', 'chartStyle'],
  lifecycleFilter: ['toggledLifecycles', 'showValuesOnSeries', 'showPercentagesOnSeries', 'stacked', 'showLegend', 'legendPosition'],
}

/** What is sent to the server. `null` while something is missing. */
export function runnable(query: InsightQuery): InsightQuery | null {
  if (whatIsMissing(query)) return null
  const next: InsightQuery = { ...query, properties: completeGroups(toGroups(query.properties)) }
  if (query.series) next.series = completeSeries(query.series)
  if (query.trendsFilter) {
    const formulas = formulasOf(query.trendsFilter).filter(({ formula }) => formula.trim() !== '')
    next.trendsFilter = withFormulas(query.trendsFilter, formulas)
  }
  if (query.retentionFilter) {
    const clean = (entity: RetentionEntity | undefined) =>
      entity?.properties ? { ...entity, properties: entity.properties.filter(isComplete) } : entity
    const { targetEntity, returningEntity } = query.retentionFilter
    next.retentionFilter = without({
      ...query.retentionFilter,
      targetEntity: clean(targetEntity),
      returningEntity: clean(returningEntity),
    })
  }
  for (const [name, keys] of Object.entries(DRAWING)) {
    const filter = next[name]
    if (typeof filter !== 'object' || filter === null) continue
    ;(next as QueryNode)[name] = Object.fromEntries(Object.entries(filter).filter(([key]) => !keys.includes(key)))
  }
  return without(next)
}

/** What still has to be chosen before the query can run, in words. */
export function whatIsMissing(query: InsightQuery): string | null {
  const { kind } = query
  const series = query.series ?? []
  if (kind === 'RetentionQuery' || kind === 'PathsQuery') return null
  if (series.length === 0) return 'Add an event or action.'
  if (kind === 'FunnelsQuery' && series.length < 2) return 'Add at least two steps.'
  return series.every(isSeriesComplete) ? null : 'Choose the property or expression that is counted.'
}

export function periodOf(query: InsightQuery): QueryInterval {
  if (query.kind === 'RetentionQuery') return (query.retentionFilter?.period?.toLowerCase() ?? 'day') as QueryInterval
  return query.interval ?? 'day'
}

/** A name for an insight without one, such as "$pageview, order placed". */
export function describeQuery(stored: QueryNode | null): string {
  const query = stored && sourceOf(stored)
  if (!isInsightQuery(query)) return query?.kind === 'HogQLQuery' ? 'SQL query' : 'Insight'
  const names = (query.series ?? []).slice(0, 4).map(seriesName)
  const formulas = formulasOf(query.trendsFilter ?? {}).map(({ custom_name, formula }) => custom_name || formula)
  switch (query.kind) {
    case 'TrendsQuery':
      return (formulas.length > 0 ? formulas : names).join(', ') || 'Trends'
    case 'FunnelsQuery':
      return names.join(' → ') || 'Funnel'
    case 'RetentionQuery': {
      const name = (entity: RetentionEntity | undefined) => (entity?.name ? eventLabel(entity.name) : 'any event')
      const { targetEntity, returningEntity } = query.retentionFilter ?? {}
      return `Retention: ${name(targetEntity)}, then ${name(returningEntity)}`
    }
    case 'PathsQuery': {
      const { startPoint, endPoint } = query.pathsFilter ?? {}
      return ['Paths', startPoint && `from ${startPoint}`, endPoint && `to ${endPoint}`].filter(Boolean).join(' ')
    }
    case 'StickinessQuery':
      return `Stickiness of ${names.join(', ')}`
    case 'LifecycleQuery':
      return `Lifecycle of ${names.join(', ')}`
  }
}
