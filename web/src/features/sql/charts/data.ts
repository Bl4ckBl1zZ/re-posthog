/** What the charts for heat maps, points, boxes, shares and numbers with a change draw, from the rows of a query. */
import { type Choice, isNumeric, isTime, type Rows, toLabel, toNumber } from '../chart-data'
import { type BoxSettings, type ChartLook, type HeatSettings, type MetricSettings, record, records, toRgb } from '../looks'

const has = ({ columns }: Rows, name: unknown): name is string => typeof name === 'string' && columns.includes(name)
const typeOf = ({ columns, types }: Rows, name: string) => types[columns.indexOf(name)] ?? ''
const isText = (type: string) => !isNumeric(type) && !isTime(type) && /String|Enum|UUID/.test(type)

// --- Heat map ----------------------------------------------------------------------------------

/** The names of the rows, as a column to sort by. PostHog's name for it. */
export const ROW_LABELS = '__heatmap_row_label__'
export const MOST_CELLS = 10_000
export const DEFAULT_GRADIENT = ['#E2E8F0', '#2563EB'] as const

/** From the lowest to the highest value. */
export const GRADIENTS: Record<string, readonly string[]> = {
  viridis: ['#440154', '#3b528b', '#21918c', '#5ec962', '#fde725'],
  plasma: ['#0d0887', '#7e03a8', '#cc4778', '#f89540', '#f0f921'],
  inferno: ['#000004', '#57106e', '#bc3754', '#f98e09', '#fcffa4'],
  magma: ['#000004', '#51127c', '#b73779', '#fc8961', '#fcfdbf'],
  cividis: ['#00224e', '#434e6c', '#7d7c78', '#bcae6c', '#fee838'],
  turbo: ['#30123b', '#28bceb', '#a4fc3c', '#fb7e21', '#7a0403'],
  blues: ['#f7fbff', '#c6dbef', '#6baed6', '#2171b5', '#08306b'],
  greens: ['#f7fcf5', '#c7e9c0', '#74c476', '#238b45', '#00441b'],
  reds: ['#fff5f0', '#fcbba1', '#fb6a4a', '#cb181d', '#67000d'],
  purples: ['#fcfbfd', '#dadaeb', '#9e9ac8', '#6a51a3', '#3f007d'],
  greys: ['#ffffff', '#d9d9d9', '#969696', '#525252', '#000000'],
  spectral: ['#9e0142', '#f46d43', '#ffffbf', '#66c2a5', '#5e4fa2'],
}

export interface HeatMap {
  x: string[]
  y: string[]
  /** By row and column. `undefined`: there is no row for it. */
  cells: (number | null | undefined)[][]
  least: number
  most: number
  notes: string[]
}

/** The columns of a heat map: those that were picked, or the first two with text and the first with numbers. */
export function heatColumns(data: Rows, settings: HeatSettings): { x: string | null; y: string | null; value: string | null } {
  const texts = data.columns.filter((name) => isText(typeOf(data, name)))
  const x = has(data, settings.xAxisColumn) ? settings.xAxisColumn : (texts[0] ?? null)
  const y = has(data, settings.yAxisColumn) ? settings.yAxisColumn : (texts.find((name) => name !== x) ?? null)
  const value = has(data, settings.valueColumn) ? settings.valueColumn : (data.columns.find((name) => isNumeric(typeOf(data, name))) ?? null)
  return { x, y, value }
}

const collator = new Intl.Collator('en', { numeric: true, sensitivity: 'base' })

/** `sort` wins over what is stored: a click on a heading. */
export function heatOf(data: Rows, settings: HeatSettings, sort?: { column: string; order: 'asc' | 'desc' } | null): HeatMap | string {
  const { x, y, value } = heatColumns(data, settings)
  if (x === null || y === null || value === null) return 'Select columns to build a 2d heatmap'
  const [xAt, yAt, valueAt] = [x, y, value].map((name) => data.columns.indexOf(name)) as [number, number, number]
  const nameOf = (item: unknown) => (item === null || item === undefined ? (settings.nullLabel ?? 'null') : toLabel(item))
  const found = new Map<string, Map<string, number | null>>()
  const names = new Set<string>()
  let isRepeated = false
  for (const row of data.rows) {
    const [across, down] = [nameOf(row[xAt]), nameOf(row[yAt])]
    names.add(across)
    const line = found.get(down) ?? new Map<string, number | null>()
    if (line.has(across)) isRepeated = true
    line.set(across, toNumber(row[valueAt]))
    found.set(down, line)
  }
  if (found.size === 0) return 'No data for selected columns'
  if (found.size * names.size > MOST_CELLS) return 'Too many cells to display'
  const columns = [...names]
  if (settings.xAxisSortOrder) columns.sort((a, b) => collator.compare(a, b) * (settings.xAxisSortOrder === 'desc' ? -1 : 1))
  const rows = [...found]
  const by = sort === undefined ? (settings.sortColumn ? { column: settings.sortColumn, order: settings.sortOrder ?? 'asc' } : null) : sort
  if (by && (by.column === ROW_LABELS || names.has(by.column))) {
    const direction = by.order === 'desc' ? -1 : 1
    rows.sort(([a, left], [b, right]) => {
      if (by.column === ROW_LABELS) return collator.compare(a, b) * direction
      const [first, second] = [left.get(by.column) ?? null, right.get(by.column) ?? null]
      // Without a value it goes last, whichever way.
      if (first === null || second === null) return Number(first === null) - Number(second === null)
      return (first - second) * direction
    })
  }
  let [least, most] = [Infinity, -Infinity]
  for (const [, line] of rows) {
    for (const item of line.values()) {
      if (item === null) continue
      least = Math.min(least, item)
      most = Math.max(most, item)
    }
  }
  return {
    x: columns,
    y: rows.map(([name]) => name),
    cells: rows.map(([, line]) => columns.map((name) => line.get(name))),
    least,
    most,
    notes: isRepeated ? ['Some cells have several rows. The last one is shown.'] : [],
  }
}

interface Stop {
  value: number
  color: string
}

/** The stops of the gradient, in the range of the data where they are relative or nobody chose any. */
export function stopsOf({ gradient, gradientPreset, gradientScaleMode }: HeatSettings, least: number, most: number): Stop[] {
  const own = records<Stop>(gradient).filter(({ value, color }) => Number.isFinite(value) && typeof color === 'string' && toRgb(color)).sort((a, b) => a.value - b.value)
  const preset = GRADIENTS[gradientPreset ?? '']
  const spread = (colors: readonly string[]) => colors.map((color, index) => ({ color, value: least + (index / (colors.length - 1)) * (most - least) }))
  const [first, last] = [own[0], own.at(-1)]
  if (!first || !last) return spread(preset ?? DEFAULT_GRADIENT)
  if (gradientScaleMode !== 'relative') return own
  const width = last.value - first.value || 1
  return own.map(({ color, value }) => ({ color, value: least + ((value - first.value) / width) * (most - least) }))
}

/** The colour of a value, and of the text on it. */
export function heatColor(value: number, stops: readonly Stop[]): { background: string; color: string } {
  const after = stops.findIndex((stop) => stop.value >= value)
  const right = stops[after] ?? stops.at(-1)!
  const left = after > 0 ? stops[after - 1]! : right
  const share = right.value === left.value ? 1 : Math.min(1, Math.max(0, (value - left.value) / (right.value - left.value)))
  const [from, to] = [toRgb(left.color) ?? [0, 0, 0], toRgb(right.color) ?? [0, 0, 0]]
  const [r, g, b] = [0, 1, 2].map((part) => Math.round(from[part]! + (to[part]! - from[part]!) * share)) as [number, number, number]
  return { background: `rgb(${r}, ${g}, ${b})`, color: 0.2126 * r + 0.7152 * g + 0.0722 * b < 140 ? '#fff' : '#000' }
}

// --- Points ------------------------------------------------------------------------------------

export interface Points {
  name: string
  /** Which column of numbers it is, for its colour. */
  order: number
  points: { x: number; y: number }[]
}

/** One set of points for each Y column. Rows without one of the two numbers have no place. */
export function pointsOf({ columns, types, rows }: Rows, { x, y }: Choice): Points[] {
  if (x === null || !isNumeric(types[columns.indexOf(x)])) return []
  const xAt = columns.indexOf(x)
  return y.filter((name) => name !== x).map((name, order) => {
    const at = columns.indexOf(name)
    const points = rows.flatMap((row) => {
      const [across, up] = [toNumber(row[xAt]), toNumber(row[at])]
      return across === null || up === null ? [] : [{ x: across, y: up }]
    })
    return { name, order, points }
  }).filter(({ points }) => points.length > 0)
}

/** The columns for points: numbers on both axes. */
export function pointColumns(data: Rows, choice: Choice): Choice {
  const numbers = data.columns.filter((name) => isNumeric(typeOf(data, name)))
  const x = choice.x !== null && numbers.includes(choice.x) ? choice.x : (numbers[0] ?? null)
  const picked = choice.y.filter((name) => name !== x)
  return { x, y: picked.length > 0 ? picked : numbers.filter((name) => name !== x).slice(0, 1), breakdown: null }
}

/** The straight line with the least squares. `null` for points that have none. */
export function fitOf(points: readonly { x: number; y: number }[]): { slope: number; start: number } | null {
  if (points.length < 2) return null
  const middle = (key: 'x' | 'y') => points.reduce((sum, point) => sum + point[key], 0) / points.length
  const [x, y] = [middle('x'), middle('y')]
  let [up, across] = [0, 0]
  for (const point of points) {
    up += (point.x - x) * (point.y - y)
    across += (point.x - x) ** 2
  }
  return across === 0 ? null : { slope: up / across, start: y - (up / across) * x }
}

// --- Boxes -------------------------------------------------------------------------------------

const PARTS = {
  min: ['min', 'minimum'],
  p25: ['p25', 'q1'],
  median: ['median', 'p50'],
  mean: ['mean', 'avg', 'average'],
  p75: ['p75', 'q3'],
  max: ['max', 'maximum'],
} as const
export type BoxPart = keyof typeof PARTS
export const BOX_PARTS = Object.keys(PARTS) as BoxPart[]
const BOX_X = ['label', 'bucket', 'date', 'day']
const BOX_SERIES = ['series', 'breakdown']

export type Box = Record<BoxPart, number> & { x: string; series: string; place: number; order: number; low: number; high: number }
export interface Boxes {
  x: string[]
  series: string[]
  boxes: Box[]
  notes: string[]
}

export type BoxColumns = Record<BoxPart, string | null> & { x: string | null; series: string | null }

/** The columns of boxes: those that were picked, or those with the usual names. */
export function boxColumns(data: Rows, settings: BoxSettings): BoxColumns {
  const named = (names: readonly string[]) => data.columns.find((name) => names.includes(name.toLowerCase())) ?? null
  const pick = (stored: unknown, names: readonly string[]) => (stored === null ? null : has(data, stored) ? stored : named(names))
  const parts = BOX_PARTS.map((part) => [part, pick(settings[`${part}Column`] ?? undefined, PARTS[part])] as const)
  return {
    ...(Object.fromEntries(parts) as Record<BoxPart, string | null>),
    x: pick(settings.xAxisColumn, BOX_X),
    series: pick(settings.seriesColumn, BOX_SERIES),
  }
}

const MOST_SERIES = 200
/** The usual length of whiskers, in heights of the box. */
const REACH = 1.5

export function boxesOf(data: Rows, settings: BoxSettings): Boxes | string {
  const picked = boxColumns(data, settings)
  const missing = BOX_PARTS.find((part) => picked[part] === null)
  if (missing) return `Select a column for ${missing}.`
  if (picked.x === null && data.rows.length > 1) return 'Select an X-axis column when the query returns more than one row.'
  const at = (name: string | null) => (name === null ? -1 : data.columns.indexOf(name))
  const [xAt, seriesAt] = [at(picked.x), at(picked.series)]
  const [xs, all, seen] = [new Map<string, number>(), new Map<string, number>(), new Set<string>()]
  const placeIn = (places: Map<string, number>, name: string) => places.get(name) ?? places.set(name, places.size).size - 1
  const boxes: Box[] = []
  let skipped = 0
  for (const row of data.rows) {
    const values = BOX_PARTS.map((part) => [part, toNumber(row[at(picked[part])])] as const)
    const box = Object.fromEntries(values) as Record<BoxPart, number>
    const { min, p25, median, mean, p75, max } = box
    // Comparing with null would take it for 0.
    if (values.some(([, value]) => value === null) || !(min <= p25 && p25 <= median && median <= p75 && p75 <= max && min <= mean && mean <= max)) {
      skipped++
      continue
    }
    const x = xAt < 0 ? 'All' : toLabel(row[xAt])
    const series = seriesAt < 0 ? 'Values' : toLabel(row[seriesAt])
    const key = JSON.stringify([x, series])
    if (seen.has(key)) return `There are several rows for ${xAt < 0 ? series : x}. Each box needs one row.`
    seen.add(key)
    const reach = settings.excludeOutliers === false ? Infinity : (p75 - p25) * REACH
    boxes.push({ ...box, x, series, place: placeIn(xs, x), order: placeIn(all, series), low: Math.max(min, p25 - reach), high: Math.min(max, p75 + reach) })
  }
  if (all.size > MOST_SERIES || all.size * xs.size > MOST_CELLS) return 'Too many boxes to display'
  if (boxes.length === 0) return 'No row has all numbers of a box, in their order.'
  return {
    x: [...xs.keys()],
    series: [...all.keys()],
    boxes,
    notes: skipped > 0 ? [`${skipped} ${skipped === 1 ? 'row is' : 'rows are'} left out: a number is missing, or they are not in order.`] : [],
  }
}

// --- A number with its change --------------------------------------------------------------------

export interface Metric {
  value: number | null
  points: (number | null)[]
  /** From the first to the last point as a share of the first. `null`: there are not two. */
  change: number | null
}

export function metricOf({ columns, rows }: Rows, column: string, { summary = 'latest' }: MetricSettings): Metric {
  const at = columns.indexOf(column)
  const points = rows.map((row) => toNumber(row[at]))
  const known = points.filter((value) => value !== null)
  const sum = known.reduce((total, value) => total + value, 0)
  const [first, last] = [known[0], known.at(-1)]
  let change: number | null = null
  if (known.length > 1 && first !== undefined && last !== undefined) change = first === last ? 0 : first === 0 ? Infinity * Math.sign(last) : (last - first) / Math.abs(first)
  return { points, change, value: known.length === 0 ? null : summary === 'total' ? sum : summary === 'average' ? sum / known.length : last! }
}

/** `+12.5%`, or `∞` where the first point says too little. */
export function writeChange(change: number): string {
  if (Math.abs(change) >= 100) return change < 0 ? '-∞' : '∞'
  const percent = Number((change * 100).toFixed(1))
  return `${percent > 0 ? '+' : ''}${percent}%`
}

// --- Automatic ----------------------------------------------------------------------------------

/** Whether PostHog draws these as a heat map when nobody chose anything. */
export const isHeat = ({ types }: Rows) => types.filter(isText).length >= 2 && types.some(isNumeric)

export const settingOf = <T extends object>(look: ChartLook, name: string): T => record<T>(look[name])
