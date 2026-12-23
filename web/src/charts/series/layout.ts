import { formatTicks, formatValue } from '../core/format'
import { truncate } from '../core/measure'
import { linearScale, logScale, type Scale } from '../core/scale'
import type { Tick } from '../core/time'
import type { GoalLine, ValueFormat, ValueRange } from '../types'

export interface ChartSeries {
  /** The same for a series and its previous period. */
  key: string
  label: string
  slot: number
  data: readonly (number | null)[]
  previous: boolean
  /** 0, the default, is on the left; the others are on the right. Not for stacks. */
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
  range?: ValueRange | undefined
  overlays?: readonly Overlay[]
  /** Text next to the axes. */
  names?: AxisNames | undefined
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
  /** The slot of its series, if there is only one. */
  slot: number | null
}

export interface Layout {
  left: number
  right: number
  top: number
  bottom: number
  y: Scale
  yLabels: string[]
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
  goals: { y: number; label: string }[]
  /** Names at the line ends, when they fit. */
  ends: { text: string; y: number }[]
}

const PERCENT: ValueFormat = { kind: 'percentage' }
const LINE = 14

export function layoutSeries(input: LayoutInput): Layout {
  const { series, count, display, percent, width, height, measure, locale } = input
  const stacked = input.stacked || percent
  const log = input.log && !stacked
  const format = percent ? PERCENT : input.format

  const high = series.map(() => new Float64Array(count).fill(NaN))
  const low = series.map(() => new Float64Array(count).fill(NaN))
  const overlays = stacked ? [] : (input.overlays ?? [])
  // Axes without a visible series leave no gap.
  const axes = stacked ? [0] : [...new Set([0, ...series.map(({ axis = 0 }) => axis)])].sort((a, b) => a - b)
  const axisOf = (s: number) => (stacked ? 0 : axes.indexOf(series[s]!.axis ?? 0))
  const spans = axes.map(() => ({ min: Infinity, max: -Infinity }))
  const include = (value: number, axis = 0) => {
    const span = spans[axis]!
    if (value < span.min) span.min = value
    if (value > span.max) span.max = value
  }
  if (stacked) {
    for (const previous of [false, true]) {
      const list = [...series.keys()].filter((s) => series[s]!.previous === previous)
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
          include(to)
        }
      }
    }
  } else {
    series.forEach(({ data }, s) => {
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
      for (const value of [...data, ...to]) if (value !== null && (!log || value > 0)) include(value, axisOf(s))
    }
  }
  const goals = input.goals.filter(
    ({ value, displayIfCrossed }) => (!log || value > 0) && (!displayIfCrossed || spans[0]!.max >= value),
  )
  goals.forEach(({ value }) => include(value))
  for (const span of spans) if (span.min > span.max) Object.assign(span, log ? { min: 1, max: 10 } : { min: 0, max: 1 })

  const top = input.showValues ? 24 : 10
  const bottom = Math.max(top + 20, height - 24 - input.footer - (input.names?.x ? 16 : 0))
  const lines = Math.min(8, Math.max(1, Math.floor((bottom - top) / 48)))
  const scales = spans.map(({ min, max }, axis) => {
    // Bars and areas start one power of ten lower, or the smallest value would have no height.
    if (log) return logScale(display === 'line' ? min : min * 0.999, max, bottom, top, lines)
    const { from, to } = rangeOf(min, max, axis === 0 && !percent ? input.range : undefined, display)
    return linearScale(from, to, bottom, top, lines, format)
  })
  const y = scales[0]!
  const yLabels = formatTicks(y.ticks, format, locale)

  for (const [s, values] of high.entries()) {
    const from = low[s]!
    const y = scales[axisOf(s)]!
    for (let index = 0; index < count; index++) {
      if (Number.isNaN(values[index]!)) continue
      values[index] = y.at(values[index]!)
      from[index] = stacked ? y.at(from[index]!) : y.base
    }
  }

  const named = input.names?.y ? 18 : 0
  const left = Math.min(width / 2, Math.ceil(Math.max(...yLabels.map(measure))) + 10 + named)
  const others = scales.slice(1).map((scale, index) => {
    const labels = formatTicks(scale.ticks, format, locale)
    const own = [...series.keys()].filter((s) => axisOf(s) === index + 1).map((s) => series[s]!.slot)
    return { y: scale, labels, room: Math.ceil(Math.max(...labels.map(measure))) + 14, slot: new Set(own).size === 1 ? own[0]! : null }
  })
  const ends = display === 'line' && !stacked && others.length === 0 && width >= 520 ? lineEnds(series, high, measure) : []
  const right = Math.max(
    left + 10,
    width -
      (others.reduce((sum, { room }) => sum + room, 0) ||
        (ends.length ? Math.ceil(Math.max(...ends.map(({ text }) => measure(text)))) + 14 : 12)),
  )
  const rightAxes = others.map(({ room: _room, ...axis }, index) => ({
    ...axis,
    x: right + 8 + others.slice(0, index).reduce((sum, { room }) => sum + room, 0),
  }))

  const plotWidth = right - left
  const slot = plotWidth / Math.max(1, count)
  const x =
    display === 'bar'
      ? (index: number) => left + (index + 0.5) * slot
      : (index: number) => (count === 1 ? (left + right) / 2 : left + (index / (count - 1)) * plotWidth)

  const hasPrevious = series.some(({ previous }) => previous)
  const hasCurrent = series.some(({ previous }) => !previous)
  const groups = stacked ? Number(hasPrevious) + Number(hasCurrent) : series.length
  const pitch = Math.min(26, (slot * 0.8) / Math.max(1, groups))
  const barWidth = pitch >= 5 ? pitch - 2 : pitch * 0.9
  const barX = (s: number, index: number) => {
    const group = stacked ? (series[s]!.previous && hasCurrent ? 1 : 0) : s
    return x(index) + (group - groups / 2) * pitch + (pitch - barWidth) / 2
  }

  return {
    left,
    right,
    top,
    bottom,
    y,
    yLabels,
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
    goals: goals.map(({ label, value }) => ({
      y: y.at(value),
      label: `${label} ${formatValue(value, input.format, { locale })}`,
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
export function nearestSeries(layout: Layout, display: Display, index: number, x: number, y: number): number | null {
  let best: number | null = null
  let distance = Infinity
  layout.high.forEach((high, s) => {
    const to = high[index]!
    const from = layout.low[s]![index]!
    if (Number.isNaN(to)) return
    const inside = y >= Math.min(from, to) && y <= Math.max(from, to)
    let gap = display === 'line' || !inside ? Math.min(Math.abs(y - to), display === 'line' ? Infinity : Math.abs(y - from)) : 0
    if (display === 'bar') {
      const start = layout.barX(s, index)
      // Sideways counts more: bars of one period stand next to each other.
      gap += 1000 * Math.max(0, start - 1 - x, x - start - layout.barWidth - 1)
    }
    // Overlapping areas: the later one is on top.
    if (gap < distance || (gap === distance && display !== 'line')) {
      best = s
      distance = gap
    }
  })
  return best
}
