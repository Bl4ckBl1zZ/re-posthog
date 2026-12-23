import type { QueryNode } from '@/api/query'

import type { HogQlFilters, HogQlNode, QueryVariables, Variable } from './api'

/** PostHog's names, as they are stored in insights. */
export const DISPLAYS = [
  { value: 'ActionsTable', label: 'Table' },
  { value: 'ActionsLineGraph', label: 'Line chart' },
  { value: 'ActionsAreaGraph', label: 'Area chart' },
  { value: 'ActionsBar', label: 'Bar chart' },
  { value: 'ActionsStackedBar', label: 'Stacked bars' },
  { value: 'ActionsPie', label: 'Pie chart' },
  { value: 'BoldNumber', label: 'Number' },
] as const
export type Display = (typeof DISPLAYS)[number]['value']

/** Names of columns. What is missing is chosen from the result. */
export interface ChartSettings {
  x?: string
  y?: string[]
  /** `null` is none, also where one would be chosen. */
  breakdown?: string | null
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
  [key: string]: unknown
}
interface StoredChart {
  xAxis?: StoredAxis
  yAxis?: StoredAxis[]
  seriesBreakdownColumn?: string | null
  [key: string]: unknown
}

/** What is saved as an insight: PostHog's `DataVisualizationNode`. */
export function toInsight(draft: Draft, variables: readonly Variable[]): QueryNode {
  const { base, chart, display } = draft
  const before = (base?.chartSettings ?? {}) as StoredChart
  const chartSettings: StoredChart = { ...before }
  if (chart.x !== undefined) {
    chartSettings.xAxis = before.xAxis?.column === chart.x ? before.xAxis : { column: chart.x }
  }
  if (chart.y !== undefined) {
    chartSettings.yAxis = chart.y.map(
      (column) => before.yAxis?.find((axis) => axis.column === column) ?? { column },
    )
  }
  if (chart.breakdown !== undefined) chartSettings.seriesBreakdownColumn = chart.breakdown
  return { ...base, kind: 'DataVisualizationNode', source: toQuery(draft, variables), display, chartSettings }
}

/** `null` for a query that is not SQL. */
export function fromInsight(query: QueryNode | null): Draft | null {
  const isWrapped = query?.kind === 'DataVisualizationNode' || query?.kind === 'DataTableNode'
  const source = (isWrapped ? query.source : query) as Partial<HogQlNode> | null | undefined
  if (source?.kind !== 'HogQLQuery' || typeof source.query !== 'string') return null
  const base: QueryNode =
    query?.kind === 'DataVisualizationNode' ? query : { kind: 'DataVisualizationNode', source }
  const { xAxis, yAxis, seriesBreakdownColumn: breakdown } = (base.chartSettings ?? {}) as StoredChart
  const values = Object.values(source.variables ?? {})
    .filter(({ value, isNull }) => isNull === true || (value !== null && value !== undefined))
    .map(({ code_name, value, isNull }) => [code_name, isNull === true ? null : value] as const)
  return {
    sql: source.query,
    filters: source.filters ?? {},
    values: Object.fromEntries(values),
    display: DISPLAYS.find(({ value }) => value === base.display)?.value ?? 'ActionsTable',
    chart: {
      ...(xAxis && { x: xAxis.column }),
      ...(yAxis && yAxis.length > 0 && { y: yAxis.map(({ column }) => column) }),
      ...(breakdown !== undefined && { breakdown }),
    },
    base,
  }
}

/** A name as SQL needs it. */
export const quoteName = (name: string) =>
  /^[A-Za-z_$][\w$]*$/.test(name) ? name : `\`${name.replaceAll('\\', '\\\\').replaceAll('`', '\\`')}\``
