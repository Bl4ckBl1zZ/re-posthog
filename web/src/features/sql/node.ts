import type { QueryNode } from '@/api/query'

import { type ChartLook, type ColumnSettings, record, records, type TableLook } from './looks'
import type { HogQlFilters, HogQlNode, QueryVariables, Variable } from './api'

/** PostHog's names, as they are stored in insights. */
export const DISPLAYS = [
  { value: 'Auto', label: 'Auto', group: 'Auto' },
  { value: 'ActionsTable', label: 'Table', group: 'Table' },
  { value: 'BoldNumber', label: 'Big number', group: 'Table' },
  { value: 'ActionsLineGraph', label: 'Line chart', group: 'Charts' },
  { value: 'Metric', label: 'Metric', group: 'Charts' },
  { value: 'ActionsBar', label: 'Bar chart', group: 'Charts' },
  { value: 'ActionsBarValue', label: 'Horizontal bar chart', group: 'Charts' },
  { value: 'ActionsStackedBar', label: 'Stacked bar chart', group: 'Charts' },
  { value: 'ActionsAreaGraph', label: 'Area chart', group: 'Charts' },
  { value: 'ActionsPie', label: 'Pie chart', group: 'Charts' },
  { value: 'ActionsDonut', label: 'Donut chart', group: 'Charts' },
  { value: 'ActionsProportionBar', label: 'Proportion bar', group: 'Charts' },
  { value: 'ScatterPlot', label: 'Scatter plot', group: 'Charts' },
  { value: 'BoxPlot', label: 'Box plot', group: 'Charts' },
  { value: 'TwoDimensionalHeatmap', label: '2d heatmap', group: 'Charts' },
] as const
export type Display = (typeof DISPLAYS)[number]['value']

/** A stored way to draw that does not exist here. It is shown as a table and kept. */
export const isUnknown = (display: unknown): display is string => typeof display === 'string' && !DISPLAYS.some(({ value }) => value === display)

/** Names of columns. What is missing is chosen from the result. */
export interface ChartSettings {
  x?: string
  y?: string[]
  /** `null` is none, also where one would be chosen. */
  breakdown?: string | null
  /** Changes of the looks. Without them, those of the insight count. */
  look?: ChartLook
  columns?: Record<string, ColumnSettings | undefined>
  table?: TableLook
}

/** How the result looks: as somebody has changed it here, or as it is stored. */
export interface StoredLooks {
  look: ChartLook
  columns: Record<string, ColumnSettings | undefined>
  table: TableLook
}

/** What a tab holds, apart from its name. */
export interface Draft {
  sql: string
  filters: HogQlFilters
  /** By `code_name`. Without an entry, the variable has its default. */
  values: Record<string, unknown>
  display: Display
  chart: ChartSettings
  /** The node it was made from. Parts of it that this page does not know are kept. */
  base?: QueryNode
}

export const emptyDraft = (sql = ''): Draft => ({ sql, filters: {}, values: {}, display: 'ActionsTable', chart: {} })

/** The text without comments and quoted text, in which nothing is a placeholder. */
const codeOf = (sql: string) => sql.replace(/--[^\n]*|\/\*[\s\S]*?(\*\/|$)|'(?:\\.|''|[^'\\])*'/g, ' ')

/** Names of the variables in the text, in the order of their first use. */
export function variablesIn(sql: string): string[] {
  const found = codeOf(sql).matchAll(/\{\s*variables\s*\.\s*(\w+)\s*\}/g)
  return [...new Set([...found].map(([, name]) => name ?? ''))]
}

export const usesFilters = (sql: string) => /\{\s*filters\b/.test(codeOf(sql))

/** Whether a `{filters(column AS name)}` leaves out the time, so that a time range says nothing there. */
export function filtersWithoutTime(sql: string): boolean {
  const calls = [...sql.matchAll(/\{\s*filters\s*\(([^{}]*)\)\s*\}/g)]
  return calls.some(([, inner]) => !/\bas\s+['"`]?timestamp\b/i.test(inner ?? ''))
}

/** The text without one of its variables. */
export const withoutVariable = (sql: string, code: string) => sql.replace(new RegExp(`\\{\\s*variables\\s*\\.\\s*${code}\\s*\\}`, 'g'), '')

export function valueOf(draft: Draft, code: string, variable: Variable | undefined): unknown {
  return Object.hasOwn(draft.values, code) ? draft.values[code] : (variable?.default_value ?? (variable?.is_multi ? [] : ''))
}

/** The query as it runs. Filters and variables are only in it where the text uses them. */
export function toQuery(draft: Draft, variables: readonly Variable[]): HogQlNode {
  const { sql, filters, base } = draft
  const { filters: _filters, variables: _variables, ...rest } = (base?.source ?? {}) as Partial<HogQlNode>
  const used: QueryVariables = {}
  for (const code of variablesIn(sql)) {
    const variable = variables.find(({ code_name }) => code_name === code)
    const id = variable?.id ?? code
    const value = valueOf(draft, code, variable)
    // Without a value the server takes the default.
    used[id] = { variableId: id, code_name: code, value, ...(value === null && { isNull: true }) }
  }
  return {
    ...rest,
    kind: 'HogQLQuery',
    query: sql,
    ...(usesFilters(sql) && { filters }),
    ...(Object.keys(used).length > 0 && { variables: used }),
  }
}

interface StoredAxis {
  column: string
  settings?: ColumnSettings
  [key: string]: unknown
}
interface StoredChart {
  xAxis?: StoredAxis
  yAxis?: StoredAxis[] | undefined
  seriesBreakdownColumn?: string | null
  [key: string]: unknown
}

export function looksOf({ chart, base }: { chart: ChartSettings; base?: QueryNode | undefined }): StoredLooks {
  const { xAxis: _x, yAxis, seriesBreakdownColumn: _split, ...look } = record<StoredChart>(base?.chartSettings)
  // The first of two that are equal, as for the table.
  const stored = records<StoredAxis>(yAxis).toReversed().map(({ column, settings }) => [column, settings] as const)
  return {
    look: chart.look ?? look,
    columns: chart.columns ?? Object.fromEntries(stored),
    table: chart.table ?? record<TableLook>(base?.tableSettings),
  }
}

/** What is saved as an insight: PostHog's `DataVisualizationNode`. */
export function toInsight(draft: Draft, variables: readonly Variable[]): QueryNode {
  const { base, chart, display } = draft
  const before = record<StoredChart>(base?.chartSettings)
  const { xAxis, yAxis, seriesBreakdownColumn } = before
  const chartSettings: StoredChart = {
    ...(chart.look ?? before),
    ...(xAxis && { xAxis }),
    ...(yAxis && { yAxis }),
    ...(seriesBreakdownColumn !== undefined && { seriesBreakdownColumn }),
  }
  if (chart.x !== undefined) {
    chartSettings.xAxis = before.xAxis?.column === chart.x ? before.xAxis : { column: chart.x }
  }
  if (chart.y !== undefined) {
    chartSettings.yAxis = chart.y.map(
      (column) => before.yAxis?.find((axis) => axis.column === column) ?? { column },
    )
  }
  if (chart.columns) {
    chartSettings.yAxis = chartSettings.yAxis?.map(({ settings: _old, ...axis }) => {
      const settings = chart.columns?.[axis.column]
      return { ...axis, ...(settings && { settings }) }
    })
  }
  if (chart.breakdown !== undefined) chartSettings.seriesBreakdownColumn = chart.breakdown
  // A way to draw that does not exist here stays until somebody chooses another one.
  const isKept = display === 'ActionsTable' && isUnknown(base?.display)
  return {
    ...base,
    kind: 'DataVisualizationNode',
    source: toQuery(draft, variables),
    display: isKept ? base?.display : display,
    chartSettings,
    ...(chart.table && { tableSettings: chart.table }),
  }
}

/** `null` for a query that is not SQL. */
export function fromInsight(query: QueryNode | null): Draft | null {
  const isWrapped = query?.kind === 'DataVisualizationNode' || query?.kind === 'DataTableNode'
  const source = (isWrapped ? query.source : query) as Partial<HogQlNode> | null | undefined
  if (source?.kind !== 'HogQLQuery' || typeof source.query !== 'string') return null
  const base: QueryNode =
    query?.kind === 'DataVisualizationNode' ? query : { kind: 'DataVisualizationNode', source }
  const { xAxis, yAxis, seriesBreakdownColumn: breakdown } = record<StoredChart>(base.chartSettings)
  const values = Object.values(source.variables ?? {})
    .filter(({ value, isNull }) => isNull === true || (value !== null && value !== undefined))
    .map(({ code_name, value, isNull }) => [code_name, isNull === true ? null : value] as const)
  return {
    sql: source.query,
    filters: source.filters ?? {},
    values: Object.fromEntries(values),
    display: DISPLAYS.find(({ value }) => value === base.display)?.value ?? 'ActionsTable',
    chart: {
      ...(typeof xAxis?.column === 'string' && { x: xAxis.column }),
      ...(Array.isArray(yAxis) && yAxis.length > 0 && { y: records<StoredAxis>(yAxis).map(({ column }) => column) }),
      ...(breakdown !== undefined && { breakdown }),
    },
    base,
  }
}

/** A name as SQL needs it. */
export const quoteName = (name: string) =>
  /^[A-Za-z_$][\w$]*$/.test(name) ? name : `\`${name.replaceAll('\\', '\\\\').replaceAll('`', '\\`')}\``
