import { formatTicks, formatValue } from '../core/format'
import { truncate } from '../core/measure'
import { linearScale, logScale, type Scale } from '../core/scale'
import type { Tick } from '../core/time'
import type { AxisLook, GoalLine, ResultLook, ValueFormat, ValueRange } from '../types'

export interface ChartSeries extends Pick<ResultLook, 'color' | 'display' | 'format' | 'trend' | 'showValues' | 'leftOutOfTotal'> {
  /** The same for a series and its previous period. */
  key: string
  label: string
  slot: number
  data: readonly (number | null)[]
  previous: boolean
  /** 0, the default, is on the left; the others are on the right. */
  axis?: number
}

/** A line of its own beside a series, such as its trend. */
export interface Overlay {
  /** Position in `series`. */
  series: number
  data: readonly (number | null)[]
  kind: 'trend' | 'average' | 'band'
  /** The other edge of a band. */
  to?: readonly (number | null)[]
}

export type Display = 'line' | 'area' | 'bar'

export interface LayoutInput {
  /** Visible series, in stacking order. */
  series: readonly ChartSeries[]
  count: number
  display: Display
  stacked: boolean
  /** Each period adds up to 100%. */
  percent: boolean
  log: boolean
  goals: readonly GoalLine[]
  format: ValueFormat
  locale: string | undefined
  width: number
  height: number
  /** Room under the time axis, for annotations. */
  footer: number
  measure: (text: string) => number
  ticks: (x: (index: number) => number) => Tick[]
  /** More room for turned text under the time axis. */
  tilt?: number
  /** The part of a period that stays empty between bars, from 0 to 1. */
  barGap?: number | undefined
  range?: ValueRange | undefined
  overlays?: readonly Overlay[]
  /** Text next to the axes. */
  names?: AxisNames | undefined
  /** For single axes, by their number. */
  axes?: readonly AxisLook[] | undefined
  /** Leaves room for the values above the points. */
  showValues?: boolean
}

export interface AxisNames {
  x?: string | undefined
  y?: string | undefined
}

export interface RightAxis {
  y: Scale
  labels: string[]
  /** Where its labels start. */
  x: number
  /** Its series, if there is only one. */
  own: ChartSeries | null
  name: { text: string; x: number } | null
}

export interface Layout {
  left: number
  right: number
  top: number
  bottom: number
  y: Scale
  yLabels: string[]
  grid: boolean
  /** Next to the axis on the left. */
  yName: string | undefined
  /** How each series is drawn, whether it is part of a stack, and where it starts. */
  kinds: Display[]
  stacks: boolean[]
  bases: number[]
  /** Which bars of a period stand on top of each other: the same number. -1 for lines. */
  groups: number[]
  /** Each period has a width, since there are bars. */
  isBand: boolean
  rightAxes: RightAxis[]
  /** Pixels, for each of `overlays`. */
  overlays: { series: number; kind: Overlay['kind']; y: Float64Array; to: Float64Array | null }[]
  x: (index: number) => number
  xTicks: Tick[]
  /** Top and bottom of each value in pixels, per series. NaN is a gap. */
  high: Float64Array[]
  low: Float64Array[]
  /** Bars: thickness, and the left edge of a series within a period. */
  barWidth: number
  barX: (series: number, index: number) => number
  goals: { y: number; label: string; color?: string | undefined; hidesLabel?: boolean | undefined; labelAt?: 'start' | 'end' | undefined }[]
  /** Names at the line ends, when they fit. */
  ends: { text: string; y: number }[]
}

const PERCENT: ValueFormat = { kind: 'percentage' }
const LINE = 14

export function layoutSeries(input: LayoutInput): Layout {
  const { series, count, display, percent, width, height, measure, locale } = input
  const kinds = series.map((one) => one.display ?? display)
  const isBand = series.length > 0 ? kinds.includes('bar') : display === 'bar'
  // In a chart of stacked bars, a line stays a line of its own.
  const stacks = kinds.map((kind) => (input.stacked || percent) && kind === display)

  const high = series.map(() => new Float64Array(count).fill(NaN))
  const low = series.map(() => new Float64Array(count).fill(NaN))
  const overlays = input.overlays ?? []
  // Axes without a visible series leave no gap.
  const axes = [...new Set([0, ...series.map(({ axis = 0 }) => axis)])].sort((a, b) => a - b)
  const axisOf = (s: number) => axes.indexOf(series[s]!.axis ?? 0)
  const looks = axes.map((axis, a) => {
    const own = [...series.keys()].filter((s) => axisOf(s) === a)
    const isStacked = own.some((s) => stacks[s])
    const look = input.axes?.[axis]
    return {
      ...look,
      isPercent: percent && isStacked,
      log: (look?.log ?? input.log) && !isStacked,
      range: look?.range ?? (a === 0 ? input.range : undefined),
      format: percent && isStacked ? PERCENT : (look?.format ?? input.format),
      own,
      // Bars start at zero, and areas nearly.
      display: own.some((s) => kinds[s] === 'bar') ? 'bar' : own.some((s) => kinds[s] === 'area') ? 'area' : own.length > 0 ? 'line' : display,
    } as const
  })
  const spans = axes.map(() => ({ min: Infinity, max: -Infinity }))
  const include = (value: number, axis = 0) => {
    const span = spans[axis]!
    if (value < span.min) span.min = value
    if (value > span.max) span.max = value
  }
  for (const [a, { own }] of looks.entries()) {
    for (const previous of [false, true]) {
      const list = own.filter((s) => stacks[s] && series[s]!.previous === previous)
      if (list.length === 0) continue
      for (let index = 0; index < count; index++) {
        let above = 0
        let below = 0
        let total = 0
        if (percent) for (const s of list) total += Math.abs(series[s]!.data[index] ?? 0)
        for (const s of list) {
          const raw = series[s]!.data[index]
          // An area cannot have a hole in the middle of the stack; a bar can.
          if ((raw === null || raw === undefined) && display === 'bar') continue
          const value = percent ? (total ? ((raw ?? 0) / total) * 100 : 0) : (raw ?? 0)
          const from = value < 0 ? below : above
          const to = from + value
          if (value < 0) below = to
          else above = to
          low[s]![index] = from
          high[s]![index] = to
          include(to, a)
        }
      }
    }
  }
  series.forEach(({ data }, s) => {
    if (stacks[s]) return
    const { log } = looks[axisOf(s)]!
    for (let index = 0; index < count; index++) {
      const value = data[index]
      if (value === null || value === undefined || !Number.isFinite(value)) continue
      // A log scale has no place for these. They become gaps.
      if (log && value <= 0) continue
      high[s]![index] = value
      include(value, axisOf(s))
    }
  })
  for (const { series: s, data, to = [] } of overlays) {
    for (const value of [...data, ...to]) if (value !== null && (!looks[axisOf(s)]!.log || value > 0)) include(value, axisOf(s))
  }
  const first = looks[0]!
  const goals = input.goals.filter(
    ({ value, displayIfCrossed }) => (!first.log || value > 0) && (!displayIfCrossed || spans[0]!.max >= value),
  )
  goals.forEach(({ value }) => include(value))
  spans.forEach((span, a) => {
    if (span.min > span.max) Object.assign(span, looks[a]!.log ? { min: 1, max: 10 } : { min: 0, max: 1 })
  })

  const hasValues = input.showValues || series.some(({ showValues }) => showValues)
  const top = hasValues ? 24 : 10
  const bottom = Math.max(top + 20, height - 24 - (input.tilt ?? 0) - input.footer - (input.names?.x ? 16 : 0))
  const lines = Math.min(8, Math.max(1, Math.floor((bottom - top) / 48)))
  const scales = spans.map(({ min, max }, a) => {
    const { log, isPercent, range, format, display } = looks[a]!
    // Bars and areas start one power of ten lower, or the smallest value would have no height.
    if (log) return logScale(display === 'line' ? min : min * 0.999, max, bottom, top, lines)
    const { from, to } = rangeOf(min, max, isPercent ? undefined : range, display)
    return linearScale(from, to, bottom, top, lines, format)
  })
  const labelsOf = (a: number) => {
    const { ticks } = scales[a]!
    return looks[a]!.labels === false ? ticks.map(() => '') : formatTicks(ticks, looks[a]!.format, locale)
  }
  const y = scales[0]!
  const yLabels = labelsOf(0)

  for (const [s, values] of high.entries()) {
    const from = low[s]!
    const y = scales[axisOf(s)]!
    for (let index = 0; index < count; index++) {
      if (Number.isNaN(values[index]!)) continue
      values[index] = y.at(values[index]!)
      from[index] = stacks[s] ? y.at(from[index]!) : y.base
    }
  }

  const yName = first.name || input.names?.y
  const left = Math.min(width / 2, Math.ceil(Math.max(...yLabels.map(measure))) + 10 + (yName ? 18 : 0))
  const others = scales.slice(1).map((scale, index) => {
    const labels = labelsOf(index + 1)
    const { own, name } = looks[index + 1]!
    // The same line in two periods is one.
    const isOne = new Set(own.map((s) => series[s]!.key)).size === 1
    const wide = Math.ceil(Math.max(...labels.map(measure)))
    return { y: scale, labels, wide, name, room: wide + 14 + (name ? 18 : 0), own: isOne ? series[own[0]!]! : null }
  })
  const isLines = kinds.every((kind) => kind === 'line') && display === 'line' && !stacks.includes(true)
  const ends = isLines && others.length === 0 && width >= 520 ? lineEnds(series, high, measure) : []
  const right = Math.max(
    left + 10,
    width -
      (others.reduce((sum, { room }) => sum + room, 0) ||
        (ends.length ? Math.ceil(Math.max(...ends.map(({ text }) => measure(text)))) + 14 : 12)),
  )
  const rightAxes = others.map(({ room: _room, wide, name, ...axis }, index) => {
    const x = right + 8 + others.slice(0, index).reduce((sum, { room }) => sum + room, 0)
    return { ...axis, x, name: name ? { text: name, x: x + wide + 12 } : null }
  })

  const plotWidth = right - left
  const slot = plotWidth / Math.max(1, count)
  const x = isBand
    ? (index: number) => left + (index + 0.5) * slot
    : (index: number) => (count === 1 ? (left + right) / 2 : left + (index / (count - 1)) * plotWidth)

  // Bars of a stack share a place. The previous period and other axes have one of their own.
  const bars = [...series.keys()].filter((s) => kinds[s] === 'bar')
  const placeOf = (s: number) => (stacks[s] ? `${series[s]!.previous} ${axisOf(s)}` : `${s}`)
  const places = [...new Set([...bars].sort((a, b) => (stacks[a] ? Number(series[a]!.previous) - Number(series[b]!.previous) : 0)).map(placeOf))]
  const groups = series.map((_, s) => (kinds[s] === 'bar' ? places.indexOf(placeOf(s)) : -1))
  // Without a wish about the gap, a few bars do not become as wide as the chart.
  const share = 1 - Math.min(0.95, Math.max(0, input.barGap ?? 0.2))
  const pitch = Math.min(input.barGap === undefined ? 26 : Infinity, (slot * share) / Math.max(1, places.length))
  const barWidth = pitch >= 5 ? pitch - 2 : pitch * 0.9
  const barX = (s: number, index: number) => x(index) + (groups[s]! - places.length / 2) * pitch + (pitch - barWidth) / 2

  return {
    left,
    right,
    top,
    bottom,
    y,
    yLabels,
    grid: first.grid !== false,
    yName,
    kinds,
    stacks,
    bases: series.map((_, s) => scales[axisOf(s)]!.base),
    groups,
    isBand,
    rightAxes,
    overlays: overlays.map(({ series: s, kind, data, to }) => {
      const place = (values: readonly (number | null)[]) => Float64Array.from(values, (value) => (value === null ? NaN : scales[axisOf(s)]!.at(value)))
      return { series: s, kind, y: place(data), to: to ? place(to) : null }
    }),
    x,
    xTicks: input.ticks(x),
    high,
    low,
    barWidth,
    barX,
    goals: goals.map(({ label, value, color, hidesLabel, labelAt }) => ({
      y: y.at(value),
      color,
      hidesLabel,
      labelAt,
      label: `${label} ${formatValue(value, first.isPercent ? input.format : first.format, { locale })}`,
    })),
    ends,
  }
}

/** What the axis has to cover. */
function rangeOf(min: number, max: number, range: ValueRange | undefined, display: Display) {
  const isFree = range?.fromZero === false && display !== 'bar'
  const from = isFree ? (range.min ?? min) : Math.min(0, min)
  const to = (display === 'bar' ? undefined : range?.max) ?? (isFree ? max : Math.max(0, max))
  // Limits that leave nothing between them count for nothing.
  return to > from ? { from, to } : { from: Math.min(0, min), to: Math.max(0, max) }
}

/** Names next to the last points, if there are few lines and they end apart. */
function lineEnds(series: readonly ChartSeries[], high: Float64Array[], measure: (text: string) => number) {
  const list = [...series.keys()].filter((s) => !series[s]!.previous)
  if (list.length < 2 || list.length > 4) return []
  const ends = list.map((s) => ({
    text: truncate(series[s]!.label, 120, measure),
    y: high[s]!.at(-1) ?? NaN,
  }))
  const sorted = ends.map((end) => end.y).sort((a, b) => a - b)
  const apart = sorted.every((y, i) => !Number.isNaN(y) && (i === 0 || y - sorted[i - 1]! >= LINE))
  return apart ? ends : []
}

/** The visible series closest to a point, within one period. */
export function nearestSeries(layout: Layout, index: number, x: number, y: number): number | null {
  let best: number | null = null
  let distance = Infinity
  layout.high.forEach((high, s) => {
    const kind = layout.kinds[s]!
    const to = high[index]!
    const from = layout.low[s]![index]!
    if (Number.isNaN(to)) return
    const inside = y >= Math.min(from, to) && y <= Math.max(from, to)
    let gap = kind === 'line' || !inside ? Math.min(Math.abs(y - to), kind === 'line' ? Infinity : Math.abs(y - from)) : 0
    if (kind === 'bar') {
      const start = layout.barX(s, index)
      // Sideways counts more: bars of one period stand next to each other.
      gap += 1000 * Math.max(0, start - 1 - x, x - start - layout.barWidth - 1)
    }
    // The point of a line is easy to miss in front of a bar.
    if (kind !== 'bar' && layout.isBand) gap = Math.hypot(y - to, x - layout.x(index)) <= 10 ? -1 : gap
    // Overlapping areas: the later one is on top.
    if (gap < distance || (gap === distance && kind !== 'line')) {
      best = s
      distance = gap
    }
  })
  return best
}
