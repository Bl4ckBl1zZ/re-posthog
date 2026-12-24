/** The looks of SQL insights: PostHog's `chartSettings` and `tableSettings`, as they are stored. */
import { type AxisLook, BREAKDOWN_NULL, type GoalLine, type ResultLook, type TrendResult, type ValueFormat } from '@/charts'
import { slotOf } from '@/features/insights/looks'
import { goalExtras, isLeftOut } from '@/features/insights/sql-extras'

export interface Formatting {
  style?: 'none' | 'number' | 'short' | 'percent' | undefined
  prefix?: string | undefined
  suffix?: string | undefined
  decimalPlaces?: number | undefined
}

/** Of a column of numbers, in a chart. A table uses the label and the formatting. */
export interface ColumnSettings {
  formatting?: Formatting | undefined
  display?:
    | {
        label?: string | undefined
        color?: string | undefined
        displayType?: 'auto' | 'line' | 'area' | 'bar' | undefined
        yAxisPosition?: 'left' | 'right' | undefined
        trendLine?: boolean | undefined
        valueLabels?: 'auto' | 'show' | 'hide' | undefined
        /** Does not count in the row with the total. */
        excludeFromTotal?: boolean | undefined
        [key: string]: unknown
      }
    | undefined
}

export interface AxisSettings {
  scale?: 'linear' | 'logarithmic' | undefined
  startAtZero?: boolean | undefined
  showGridLines?: boolean | undefined
  showTicks?: boolean | undefined
  label?: string | undefined
}

export interface StoredGoal {
  label: string
  value: number
  calculation?: 'fixed' | 'mean' | 'median' | 'min' | 'max' | undefined
  scope?: 'all' | 'series' | undefined
  displayIfCrossed?: boolean | undefined
  borderColor?: string | undefined
  /** Without it, the label is there. */
  displayLabel?: boolean | undefined
  position?: 'start' | 'end' | undefined
}

/** `chartSettings` without the columns. What is not here is kept and not drawn. */
export interface ChartLook {
  leftYAxisSettings?: AxisSettings | undefined
  rightYAxisSettings?: AxisSettings | undefined
  /** For axes that do not say it themselves. */
  yAxisAtZero?: boolean | undefined
  xAxisLabel?: string | undefined
  goalLines?: StoredGoal[] | undefined
  /** By the value of the column that splits. */
  resultCustomizations?: Record<string, ValueLook | undefined> | undefined
  showLegend?: boolean | undefined
  legendPosition?: string | undefined
  chartStyle?: { curve?: string | undefined; [key: string]: unknown } | null | undefined
  showValuesOnSeries?: boolean | undefined
  showNullsAsZero?: boolean | undefined
  stackBars100?: boolean | undefined
  showMovingAverage?: boolean | undefined
  movingAverageIntervals?: number | undefined
  colorBarsByCategory?: boolean | undefined
  xAxisDateFormat?: string | undefined
  /** In degrees. */
  xAxisTickRotation?: number | undefined
  showXAxisTicks?: boolean | undefined
  showXAxisBorder?: boolean | undefined
  showYAxisBorder?: boolean | undefined
  valueLabelPosition?: 'end' | 'center' | undefined
  valueLabelBackground?: boolean | undefined
  valueLabelColor?: string | undefined
  valueLabelBackgroundColor?: string | undefined
  valueLabelFontSize?: number | undefined
  valueLabelRotation?: number | undefined
  /** The part between bars that stays empty, from 0 to 1. */
  barGap?: number | undefined
  showTotalRow?: boolean | undefined
  showLastPointAsIncomplete?: boolean | undefined
  /** Without it, there are none. */
  showAnnotations?: boolean | undefined
  /** Only those of one level. */
  annotationsScope?: string | undefined
  heatmap?: HeatSettings | undefined
  scatter?: ScatterSettings | undefined
  boxPlot?: BoxSettings | undefined
  metric?: MetricSettings | undefined
  pie?: PieSettings | undefined
  /** An older form of the total in `pie`. */
  showPieTotal?: boolean | undefined
  [key: string]: unknown
}

export interface HeatSettings {
  xAxisColumn?: string | undefined
  xAxisSortOrder?: 'asc' | 'desc' | undefined
  xAxisLabel?: string | undefined
  yAxisColumn?: string | undefined
  yAxisLabel?: string | undefined
  valueColumn?: string | undefined
  nullLabel?: string | undefined
  nullValue?: string | undefined
  gradient?: { value: number; color: string }[] | undefined
  gradientPreset?: string | undefined
  gradientScaleMode?: 'absolute' | 'relative' | undefined
  sortColumn?: string | undefined
  sortOrder?: 'asc' | 'desc' | undefined
}

export interface ScatterSettings {
  xScale?: 'linear' | 'logarithmic' | undefined
  xStartAtZero?: boolean | undefined
  showBestFit?: boolean | undefined
}

/** What PostHog draws where nobody has chosen anything, for the settings that our charts would draw in another way. */
export const withUsual = (look: ChartLook): ChartLook => ({
  ...look,
  valueLabelBackground: look.valueLabelBackground ?? true,
  showTotalRow: look.showTotalRow ?? true,
  barGap: look.barGap ?? 0.2,
})

export const isSmooth = ({ chartStyle }: ChartLook) => chartStyle?.curve !== 'linear'

/** The same for a pie, a ring or a bar of shares. The total is there with the values, and always in a bar. */
export function pieOf({ pie, showPieTotal }: ChartLook, isBar = false) {
  const { sliceContent, valueDisplay, showTotal } = record<PieSettings>(pie)
  const content = sliceContent ?? 'values'
  return { sliceContent: content, valueDisplay: valueDisplay ?? 'absolute', showTotal: showTotal ?? showPieTotal ?? (isBar || content === 'values') } as const
}

/** What PostHog stores when somebody chooses a pie or a ring: names on the slices, and in a ring the total. */
export function pickedLook(look: ChartLook, display: string): ChartLook {
  const pie = record<PieSettings>(look.pie)
  if (display !== 'ActionsPie' && display !== 'ActionsDonut') return look
  return { ...look, pie: { ...pie, sliceContent: pie.sliceContent ?? 'labels', ...(display === 'ActionsDonut' && { showTotal: pie.showTotal ?? true }) } }
}

/** Where the legend is if nobody says so. */
export const legendPlace = (display: string) => (display === 'ActionsPie' || display === 'ActionsDonut' ? 'right' : display === 'ActionsProportionBar' ? 'bottom' : 'top')

/** Names of columns. `null` is none, also where one has the usual name. */
export interface BoxSettings {
  xAxisColumn?: string | null | undefined
  seriesColumn?: string | null | undefined
  minColumn?: string | null | undefined
  p25Column?: string | null | undefined
  medianColumn?: string | null | undefined
  meanColumn?: string | null | undefined
  p75Column?: string | null | undefined
  maxColumn?: string | null | undefined
  excludeOutliers?: boolean | undefined
}

export interface MetricSettings {
  summary?: 'total' | 'average' | 'latest' | undefined
  showChange?: boolean | undefined
  changeIncreaseColor?: string | undefined
  changeDecreaseColor?: string | undefined
  /** The line has the colour of the change too. */
  colorByDirection?: boolean | undefined
  lineIncreaseColor?: string | undefined
  lineDecreaseColor?: string | undefined
}

export interface PieSettings {
  sliceContent?: 'labels' | 'values' | 'none' | undefined
  valueDisplay?: 'absolute' | 'percentage' | undefined
  showTotal?: boolean | undefined
}

export interface ValueLook {
  assignmentBy?: string | undefined
  color?: string | undefined
  customColor?: string | undefined
  label?: string | undefined
  [key: string]: unknown
}

export interface TableLook {
  columns?: { column: string; settings?: ColumnSettings | undefined }[] | undefined
  conditionalFormatting?: Rule[] | undefined
  /** Names of columns that stay at the left. */
  pinnedColumns?: string[] | undefined
  /** Rows become columns. */
  transpose?: boolean | undefined
  [key: string]: unknown
}

export type Condition =
  | 'equals'
  | 'not_equals'
  | 'greater_than'
  | 'greater_than_equal'
  | 'less_than'
  | 'less_than_equal'
  | 'is_null'
  | 'is_not_null'

export interface Rule {
  id: string
  templateId: Condition
  columnName: string
  /** What the value is compared with, as text. */
  input: string
  color: string
  /** The theme for which the colour was chosen. */
  colorMode?: 'light' | 'dark' | undefined
  /** What PostHog runs. It says the same as `templateId`, by which we go. */
  bytecode: unknown[]
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

/** An object from an insight, or an empty one: what is stored there can be anything. */
export const record = <T extends object>(value: unknown): T => (isRecord(value) ? value : {}) as T
export const records = <T extends object>(value: unknown): T[] => (Array.isArray(value) ? value.filter(isRecord) : []) as T[]
const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)

/** The same without what is `undefined`, and without objects in which nothing is left. */
export function tidy<T extends object>(value: T): T | undefined {
  const entries = Object.entries(value).flatMap(([key, item]: [string, unknown]) => {
    const kept: unknown = isRecord(item) ? tidy(item) : item
    return kept === undefined ? [] : [[key, kept] as const]
  })
  return entries.length > 0 ? (Object.fromEntries(entries) as T) : undefined
}

// --- Colours ---------------------------------------------------------------------------------

/** The colours of our charts in the light theme, in their order. Stored ones follow the theme of the reader. */
export const PALETTE = ['#257de0', '#f47230', '#00b894', '#f2a600', '#ee7fac', '#008a17', '#6a4ce2', '#ec4647'] as const

/** A slot of the charts for one of our colours, or the colour itself. Text that is no colour counts for nothing. */
export function colorLook(color: unknown): Pick<ResultLook, 'slot' | 'color'> {
  if (typeof color !== 'string') return {}
  const known = color.toLowerCase()
  const slot = PALETTE.findIndex((one) => one === known)
  if (slot >= 0) return { slot }
  // The same colour of PostHog's theme as in the other insights.
  const preset = slotOf(known)
  if (preset !== undefined) return { slot: preset }
  return toRgb(known) ? { color: known } : {}
}

export function toRgb(color: string): [number, number, number] | null {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(color)?.[1]
  if (hex) {
    const full = hex.length === 3 ? [...hex].map((digit) => digit + digit).join('') : hex
    return [0, 2, 4].map((at) => parseInt(full.slice(at, at + 2), 16)) as [number, number, number]
  }
  const parts = /^rgba?\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})\s*(?:,\s*[\d.]+\s*)?\)$/.exec(color)
  return parts ? [Number(parts[1]), Number(parts[2]), Number(parts[3])] : null
}

// --- Numbers ---------------------------------------------------------------------------------

const decimalsOf = ({ decimalPlaces }: Formatting) =>
  typeof decimalPlaces === 'number' && decimalPlaces >= 0 ? Math.min(20, Math.trunc(decimalPlaces)) : undefined

/** How a chart writes the values of a column. */
export function formatOf(formatting: Formatting = {}): ValueFormat {
  const decimals = decimalsOf(formatting)
  const [prefix, postfix] = [text(formatting.prefix), text(formatting.suffix)]
  return {
    kind: formatting.style === 'short' ? 'short' : formatting.style === 'percent' ? 'percentage_scaled' : 'numeric',
    ...(decimals !== undefined && { decimals }),
    ...(prefix !== undefined && { prefix }),
    ...(postfix !== undefined && { postfix }),
  }
}

/** The text of a cell, or `null` for one that is shown as it is. */
export function formatCell(value: unknown, formatting: Formatting | undefined, write: (value: number, format: ValueFormat) => string): string | null {
  if (!formatting || (typeof value !== 'number' && typeof value !== 'string')) return null
  const { style = 'none' } = formatting
  const format = formatOf(formatting)
  const around = (inner: string) => `${format.prefix ?? ''}${inner}${format.postfix ?? ''}`
  if (typeof value === 'number' && style !== 'none') return write(value, format)
  if (typeof value === 'number' && format.decimals !== undefined) return around(value.toFixed(format.decimals))
  return format.prefix !== undefined || format.postfix !== undefined ? around(String(value)) : null
}

// --- Charts ----------------------------------------------------------------------------------

export type SeriesKind = 'line' | 'area' | 'bar'

/** The key of a value in `resultCustomizations`. */
export const valueKey = (value: unknown): string => (value === null || value === undefined ? BREAKDOWN_NULL : typeof value === 'string' ? value : JSON.stringify(value))

/**
 * How one line or set of bars looks. With a column that splits, the colour and name are those of the value,
 * and the rest is that of the column of numbers.
 */
export function seriesLook(settings: ColumnSettings | undefined, base: SeriesKind, split?: { look: ValueLook | undefined; prefix: string }): ResultLook {
  const { formatting, display = {} } = record<ColumnSettings>(settings)
  const chosen = record<ValueLook>(split?.look)
  const label = split ? text(chosen.label) : text(display.label)
  const kind = display.displayType
  return {
    ...(split ? colorLook(chosen.customColor ?? chosen.color) : colorLook(display.color)),
    ...(label !== undefined && { label: `${split?.prefix ?? ''}${label}` }),
    axis: display.yAxisPosition === 'right' ? 1 : 0,
    display: kind === 'line' || kind === 'area' || kind === 'bar' ? kind : base,
    format: formatOf(record<Formatting>(formatting)),
    ...(!split && display.trendLine === true && { trend: true }),
    ...(!split && display.valueLabels === 'show' && { showValues: true }),
    ...(!split && display.valueLabels === 'hide' && { showValues: false }),
    // Shares do not add up.
    ...((isLeftOut(display) || record<Formatting>(formatting).style === 'percent') && { leftOutOfTotal: true }),
  }
}

/**
 * Two things that would draw nonsense: a line on an axis of shares next to parts of 100 %, and an empty
 * axis on the left when all is on the right.
 */
export function fitLooks(results: readonly TrendResult[], look: ChartLook, isPercent: boolean): { results: TrendResult[]; axes: AxisLook[] } {
  const isRight = results.length > 0 && results.every((one) => one.look?.axis === 1)
  const fitted = results.map((one) => ({
    ...one,
    look: { ...one.look, axis: isRight ? 0 : (one.look?.axis ?? 0), ...(isPercent && (isRight || !one.look?.axis) && { display: 'bar' as const }) },
  }))
  const [left, right] = [record<AxisSettings>(look.leftYAxisSettings), record<AxisSettings>(look.rightYAxisSettings)]
  const axisOf = (settings: AxisSettings, axis: number): AxisLook => ({
    log: settings.scale === 'logarithmic',
    range: { fromZero: (settings.startAtZero ?? look.yAxisAtZero) !== false },
    name: text(settings.label),
    grid: settings.showGridLines !== false,
    labels: settings.showTicks !== false,
    format: fitted.find((one) => one.look.axis === axis)?.look.format,
  })
  return { results: fitted, axes: isRight ? [axisOf(right, 0)] : [axisOf(left, 0), axisOf(right, 1)] }
}

const CALCULATIONS: Record<string, (values: number[]) => number> = {
  mean: (values) => values.reduce((sum, value) => sum + value, 0) / values.length,
  median: (values) => {
    const sorted = values.toSorted((a, b) => a - b)
    const middle = Math.floor(sorted.length / 2)
    return sorted.length % 2 === 1 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2
  },
  min: (values) => values.reduce((least, value) => Math.min(least, value), Infinity),
  max: (values) => values.reduce((most, value) => Math.max(most, value), -Infinity),
}

/** The goal lines, with the values of those that follow from the numbers on the left axis. */
export function goalsOf({ goalLines }: ChartLook, results: readonly TrendResult[], isPercent = false): GoalLine[] {
  const left = results.filter((one) => !one.look?.axis)
  // PostHog multiplies percentages before it draws them, so its fixed lines are 100 times as high.
  const factor = !isPercent && left[0]?.look?.format?.kind === 'percentage_scaled' ? 0.01 : 1
  return records<StoredGoal>(goalLines).flatMap((stored): GoalLine[] => {
    const { label, value, calculation, scope, displayIfCrossed } = stored
    const more = { ...goalExtras(stored), ...(displayIfCrossed === true && { displayIfCrossed }) }
    const name = text(label) ?? 'Goal'
    const calculate = calculation && CALCULATIONS[calculation]
    if (!calculate) return typeof value === 'number' && Number.isFinite(value) ? [{ label: name, value: value * factor, ...more }] : []
    if (isPercent) return []
    return (scope === 'series' ? left.map((one) => [one]) : [left]).flatMap((group) => {
      const values = group.flatMap(({ data }) => data.filter((item) => item !== null))
      const own = scope === 'series' ? `${name} · ${group[0]?.look?.label ?? group[0]?.label ?? ''}` : name
      return values.length > 0 ? [{ label: own, value: calculate(values), ...more }] : []
    })
  })
}

// --- Tables ----------------------------------------------------------------------------------

export const settingsOf = (table: TableLook, column: string): ColumnSettings | undefined =>
  records<{ column: string; settings?: ColumnSettings }>(table.columns).find((one) => one.column === column)?.settings

export const CONDITIONS: { value: Condition; label: string; sign: string; noInput?: boolean; numbersOnly?: boolean }[] = [
  { value: 'equals', label: 'is', sign: '=' },
  { value: 'not_equals', label: 'is not', sign: '≠' },
  { value: 'greater_than', label: 'is above', sign: '>', numbersOnly: true },
  { value: 'greater_than_equal', label: 'is at least', sign: '≥', numbersOnly: true },
  { value: 'less_than', label: 'is below', sign: '<', numbersOnly: true },
  { value: 'less_than_equal', label: 'is at most', sign: '≤', numbersOnly: true },
  { value: 'is_null', label: 'is missing', sign: '= null', noInput: true },
  { value: 'is_not_null', label: 'is not missing', sign: '≠ null', noInput: true },
]

/** What PostHog's own compiler makes of `return value > input`: it wants that in each rule. */
export function bytecodeOf(condition: Condition): unknown[] {
  const [STRING, GLOBAL, NULL, RETURN] = [32, 1, 31, 38]
  const input = [STRING, 'input', GLOBAL, 1]
  const value = [STRING, 'value', GLOBAL, 1]
  const codes = { equals: 11, not_equals: 12, greater_than: 13, greater_than_equal: 14, less_than: 15, less_than_equal: 16, is_null: 11, is_not_null: 12 }
  const other = condition === 'is_null' || condition === 'is_not_null' ? [NULL] : input
  return ['_H', 1, ...other, ...value, codes[condition], RETURN]
}

const isNumber = (type: string) => /Int|Float|Decimal/.test(type)
const isDate = (type: string) => /Date/.test(type)

/** A time in milliseconds. Without a zone of its own, the input is in that of the value. */
function toTime(value: string, zone: string): number {
  const iso = value.trim().replace(' ', 'T')
  const day = /^\d{4}-\d\d-\d\d$/.test(iso) ? `${iso}T00:00:00` : iso
  return Date.parse(/(Z|[+-]\d\d:?\d\d)$/.test(day) ? day : day + zone)
}

/** Whether a rule applies to a value of a column with this ClickHouse type. */
export function matches({ templateId, input }: Rule, value: unknown, type: string): boolean {
  if (templateId === 'is_null') return value === null || value === undefined
  if (templateId === 'is_not_null') return value !== null && value !== undefined
  if (value === null || value === undefined) return templateId === 'not_equals'
  let [left, right]: [string | number, string | number] = [typeof value === 'string' ? value : JSON.stringify(value), String(input ?? '')]
  if (isNumber(type)) [left, right] = [Number(value), right.trim() === '' ? NaN : Number(right)]
  else if (isDate(type)) {
    const zone = /(Z|[+-]\d\d:?\d\d)$/.exec(left)?.[1] ?? 'Z'
    ;[left, right] = [toTime(left, zone), toTime(right, zone)]
  } else if (typeof value === 'boolean') right = right.trim().toLowerCase()
  // A rule that nobody finished says nothing about any value.
  if (typeof right === 'number' && Number.isNaN(right)) return false
  switch (templateId) {
    case 'equals':
      return left === right
    case 'not_equals':
      return left !== right
    case 'greater_than':
      return left > right
    case 'greater_than_equal':
      return left >= right
    case 'less_than':
      return left < right
    case 'less_than_equal':
      return left <= right
    default:
      return false
  }
}

/** The colours of a cell: those of the first rule that applies. */
export function cellColors(rules: readonly Rule[], column: string, value: unknown, type: string): { background: string; color: string } | undefined {
  const rule = rules.find((one) => one.columnName === column && matches(one, value, type))
  const rgb = rule && toRgb(String(rule.color))
  if (!rgb) return undefined
  // As in PostHog: a colour for the light theme is darker in the dark one, and the other way round.
  const shift = (by: number) => rgb.map((part) => Math.max(0, Math.min(255, part + by)))
  const [light, dark] = rule.colorMode === 'dark' ? [shift(77), rgb] : [rgb, shift(-77)]
  const write = (parts: readonly number[]) => `rgb(${parts.join(', ')})`
  const on = ([r = 0, g = 0, b = 0]: readonly number[]) => (0.2126 * r + 0.7152 * g + 0.0722 * b < 140 ? '#fff' : '#000')
  return { background: `light-dark(${write(light)}, ${write(dark)})`, color: `light-dark(${on(light)}, ${on(dark)})` }
}
