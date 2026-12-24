import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { cell, type TableData } from '../core/csv'
import { formatShare, formatValue } from '../core/format'
import { schedule, useHidden } from '../core/hooks'
import { textWidth } from '../core/measure'
import { repaint } from '../core/png'
import { colorOf, slotMarker } from '../core/slots'
import { readTheme, useThemeVersion } from '../core/theme'
import type { Tick } from '../core/time'
import type { Annotation, AnnotationStyle, AxisLook, BottomAxisLook, ChartProps, GoalLine, LegendProps, ValueFormat, ValueRange, ValueTextLook } from '../types'
import { Frame } from '../ui/Frame'
import { Legend } from '../ui/Legend'
import { Plot, type Move, type Tip } from '../ui/Plot'
import type { SwatchSpec } from '../ui/Swatch'
import { lead, slopesOf } from './curve'
import { drawSeries } from './draw'
import { type AxisNames, layoutSeries, nearestSeries, type ChartSeries, type Display, type Overlay } from './layout'
import { confidenceBand, movingAverage, trendLine } from './trends'

export interface SeriesAxis {
  count: number
  /** Heading of the first table column. */
  name: string
  /** Changes when the axis does. */
  ticks: (x: (index: number) => number, measure: (text: string) => number) => Tick[]
  title: (index: number, previous: boolean) => string
  /** First period still in progress; `count` when there is none. */
  incompleteFrom: number
}

export interface SeriesMark {
  index: number
  text: string
  note: Annotation
}

/** Gives the mark below a period, also below one without notes, where the mouse is. */
export type MarkSlot = (index: number, title: string, notes: readonly Annotation[]) => ReactNode

/** More to see in a chart of series, all off unless asked for. */
export interface SeriesExtras {
  /** Writes the values at their points. */
  showValues?: boolean
  range?: ValueRange | undefined
  /** Names of the axes. */
  names?: AxisNames | undefined
  /** Curves instead of straight lines between the points. */
  smooth?: boolean
  /** A straight line through each line. */
  trends?: boolean
  /** The mean of so many periods, for each line. */
  average?: number | undefined
  /** A band around each line, which would hold its mean in so many percent of cases. */
  confidence?: number | undefined
  /** What `showValues` writes, if not the value. By the place in all series. */
  valueText?: ((series: number, index: number) => string | undefined) | undefined
  /** Settings of single axes, by the number that results have in their look. */
  axes?: readonly AxisLook[] | undefined
  bottomAxis?: BottomAxisLook | undefined
  /** The line of the axis on the left. Default false. */
  leftBorder?: boolean | undefined
  /** The part of a period that stays empty between bars, from 0 to 1. */
  barGap?: number | undefined
  valueLook?: ValueTextLook | undefined
  /** The sum at the pointer. Without it, only stacks have one. */
  showTotal?: boolean | undefined
  /** The last period counts as still in progress, whatever the time says. */
  openEnd?: boolean | undefined
}

interface SeriesChartProps extends ChartProps, LegendProps, SeriesExtras {
  series: readonly ChartSeries[]
  axis: SeriesAxis
  display?: Display
  stacked?: boolean
  percent?: boolean
  log?: boolean
  goals?: readonly GoalLine[] | undefined
  annotations?: readonly SeriesMark[]
  annotationStyle?: AnnotationStyle | undefined
  /** In place of the marks of this chart. */
  markSlot?: MarkSlot | undefined
  /** The first and the last period that somebody dragged over. */
  onZoom?: ((from: number, to: number) => void) | undefined
  format?: ValueFormat | undefined
  /** More to say about one value, such as the counts behind a rate. */
  detail?: ((series: number, index: number) => string | undefined) | undefined
  onPick?: ((series: number, index: number) => void) | undefined
  notes?: (string | false)[]
}

const NUMERIC: ValueFormat = { kind: 'numeric' }
const NONE: never[] = []
const ROWS = 10
const measure = (text: string) => textWidth(text)

/** Lines, areas and bars over a shared axis. The charts below are thin layers over this one. */
export function SeriesChart(props: SeriesChartProps) {
  const { axis: given, openEnd = false } = props
  const axis = useMemo(() => (openEnd ? { ...given, incompleteFrom: Math.max(0, Math.min(given.incompleteFrom, given.count - 1)) } : given), [given, openEnd])
  const {
    series,
    display = 'line',
    percent = false,
    stacked = false,
    log = false,
    annotations = NONE,
    format = NUMERIC,
    locale,
  } = props
  const keys = useMemo(() => [...new Set(series.map(({ key }) => key))], [series])
  const hidden = useHidden(keys, props.hidden, props.onHiddenChange)
  const [highlight, setHighlight] = useState<string | null>(null)
  const { has } = hidden
  const visible = useMemo(() => [...series.keys()].filter((s) => !has(series[s]!.key)), [series, has])
  // One entry per series, also for one that only the previous period has.
  const entries = keys.map((key) => series.find((one) => one.key === key && !one.previous) ?? series.find((one) => one.key === key)!)
  const kindOf = (one: ChartSeries) => ((one.display ?? display) === 'line' ? 'line' : 'fill')
  const showLegend = props.legend ?? keys.length > 1

  const inProgress = axis.incompleteFrom < axis.count
  const table = (): TableData => {
    const compared = series.some(({ previous }) => previous)
    const data = [...series.keys()]
    return {
      columns: [
        axis.name,
        // Second, so that it is there however many series follow.
        ...(inProgress ? ['Status'] : []),
        ...(compared ? ['Previous period'] : []),
        ...series.map(({ label, previous }) => (previous ? `${label} (previous)` : label)),
      ],
      rows: Array.from({ length: axis.count }, (_, index) => [
        cell(axis.title(index, false)),
        ...(inProgress ? [cell(index >= axis.incompleteFrom ? 'In progress' : 'Complete')] : []),
        ...(compared ? [cell(axis.title(index, true))] : []),
        ...data.map((s) => {
          const value = series[s]!.data[index] ?? null
          return cell(value, formatValue(value, series[s]!.format ?? format, { locale }))
        }),
      ]),
    }
  }

  const nonPositive =
    !stacked && !percent && series.some((one) => (props.axes?.[one.axis ?? 0]?.log ?? log) && one.data.some((v) => v !== null && v <= 0))
  return (
    <Frame
      chart={props}
      table={table}
      empty={axis.count === 0 || series.every(({ data }) => data.every((value) => value === null))}
      legend={
        showLegend && (
          <Legend
            items={entries.map((one) => ({
              key: one.key,
              label: one.label,
              swatch: { slot: one.slot, color: one.color, kind: kindOf(one) },
            }))}
            hidden={hidden}
            onHighlight={setHighlight}
          />
        )
      }
      notes={[
        inProgress && (display === 'bar' ? 'Pale with dashed edge: still in progress' : 'Dotted: still in progress'),
        series.some(({ previous }) => previous) &&
          (display === 'bar' ? 'Faded: previous period' : 'Faded dashes: previous period'),
        nonPositive && 'Zero and negative values are not shown on a log scale',
        ...(props.notes ?? []),
      ]}
    >
      {(width, height) => (
        <Drawing
          {...{ series, visible, axis, display, percent, stacked, log, annotations, format, highlight, width, height }}
          title={props.title}
          goals={props.goals ?? NONE}
          locale={locale}
          detail={props.detail}
          onPick={props.onPick}
          onZoom={props.onZoom}
          markSlot={props.markSlot}
          annotationStyle={props.annotationStyle ?? 'markers'}
          extras={props}
        />
      )}
    </Frame>
  )
}

interface Focus {
  index: number
  /** Position in `visible`; null when the period has no values. */
  at: number | null
}

interface DrawingProps {
  title: string
  series: readonly ChartSeries[]
  visible: readonly number[]
  axis: SeriesAxis
  display: Display
  stacked: boolean
  percent: boolean
  log: boolean
  goals: readonly GoalLine[]
  annotations: readonly SeriesMark[]
  format: ValueFormat
  locale: string | undefined
  highlight: string | null
  width: number
  height: number
  detail: SeriesChartProps['detail']
  onPick: SeriesChartProps['onPick']
  onZoom: SeriesChartProps['onZoom']
  markSlot: MarkSlot | undefined
  annotationStyle: AnnotationStyle
  extras: SeriesExtras
}

function Drawing(props: DrawingProps) {
  const { series, visible, axis, display, stacked, percent, log, goals, annotations } = props
  const { format, locale, highlight, width, height, onZoom, markSlot, annotationStyle } = props
  /** The period under the mouse, also while it is on the marks below. */
  const [near, setNear] = useState<number | null>(null)
  const [isInside, setIsInside] = useState(false)
  const { showValues = false, smooth = false, range, names, trends = false, average, confidence, axes, bottomAxis, leftBorder, barGap, valueLook } = props.extras
  const canvas = useRef<HTMLCanvasElement>(null)
  const themeVersion = useThemeVersion()
  const shown = useMemo(() => visible.map((s) => series[s]!), [series, visible])
  const footer = annotations.length || markSlot ? 22 : 0
  const { count, ticks, incompleteFrom } = axis
  const overlays = useMemo(
    () =>
      shown.flatMap(({ data, previous, axis = 0, trend, ...one }, s): Overlay[] => {
        const kind = one.display ?? display
        // Straight lines have no meaning on a log scale, and a stack has no line of its own.
        if ((axes?.[axis]?.log ?? log) || ((stacked || percent) && kind === display)) return []
        return [
          ...(confidence && kind !== 'bar' ? [{ series: s, kind: 'band' as const, ...confidenceBand(data, confidence / 100) }] : []),
          ...((trend ?? (trends && kind !== 'bar')) ? [{ series: s, kind: 'trend' as const, data: trendLine(data, previous ? count : incompleteFrom) }] : []),
          ...(average && kind !== 'bar' ? [{ series: s, kind: 'average' as const, data: movingAverage(data, average) }] : []),
        ]
      }),
    [shown, display, stacked, percent, log, axes, trends, average, confidence, count, incompleteFrom],
  )
  const turn = bottomAxis?.labels === false ? 0 : (Math.min(90, Math.abs(bottomAxis?.rotation ?? 0)) * Math.PI) / 180
  /** The height of the longest text when it is turned. With endless room, every period has its own. */
  const tilt = useMemo(
    () => (turn > 0 ? Math.min(height / 3, Math.max(0, ...ticks((index) => index * 1e6, measure).map(({ label }) => measure(label))) * Math.sin(turn)) : 0),
    [turn, ticks, height],
  )
  const layout = useMemo(
    () =>
      layoutSeries({
        series: shown,
        count,
        display,
        stacked,
        percent,
        log,
        goals,
        format,
        locale,
        width,
        height,
        footer,
        measure,
        // Turned texts need the room of their height beside each other.
        ticks: (x) => ticks(x, turn > 0 ? (text) => Math.min(measure(text), 14 / Math.sin(turn)) : measure),
        tilt,
        barGap,
        range,
        overlays,
        names,
        axes,
        showValues,
      }),
    [shown, count, display, stacked, percent, log, goals, format, locale, width, height, footer, ticks, turn, tilt, barGap, range, overlays, names, axes, showValues],
  )
  /** All that a part of a stack is measured against. */
  const wholeOf = useCallback(
    (s: number, index: number) => {
      const rest = shown.filter((one, other) => layout.stacks[other] && !one.previous && (one.axis ?? 0) === (shown[s]!.axis ?? 0))
      return percent && layout.stacks[s] ? rest.reduce((sum, one) => sum + Math.abs(one.data[index] ?? 0), 0) : null
    },
    [shown, percent, layout],
  )
  const { valueText: ownText } = props.extras
  const valueText = useCallback(
    (s: number, index: number) => {
      const own = ownText?.(visible[s]!, index)
      if (own !== undefined) return own
      const value = shown[s]!.data[index] ?? 0
      const whole = wholeOf(s, index)
      if (whole === null) return formatValue(value, shown[s]!.format ?? format, { locale })
      return formatShare(whole ? value / whole : 0, locale)
    },
    [shown, visible, ownText, wholeOf, format, locale],
  )
  useEffect(
    () =>
      schedule(() => {
        const element = canvas.current
        if (!element?.parentElement) return
        const theme = readTheme(element.parentElement)
        const input = { layout, series: shown, count, incompleteFrom, highlight, names, showValues, smooth, valueText, bottomAxis, leftBorder, valueLook }
        drawSeries(element, width, height, theme, input)
        repaint.set(element, (scale) => {
          const copy = document.createElement('canvas')
          drawSeries(copy, width, height, theme, input, scale)
          return copy
        })
      }),
    [layout, shown, count, incompleteFrom, highlight, names, showValues, smooth, valueText, bottomAxis, leftBorder, valueLook, width, height, themeVersion],
  )

  const hit = (x: number, y: number): Focus | null => {
    if (!count || x < layout.left - 12 || x > layout.right + 12 || y > layout.bottom + 24 + tilt) return null
    const span = layout.right - layout.left
    const raw = layout.isBand ? ((x - layout.left) / span) * count - 0.5 : ((x - layout.left) / span) * (count - 1)
    const index = Math.min(count - 1, Math.max(0, Math.round(raw)))
    return { index, at: nearestSeries(layout, index, x, y) }
  }

  const step = (focus: Focus | null, move: Move): Focus | null => {
    if (!count) return null
    // From the top of the drawing down.
    const order = (index: number) =>
      [...shown.keys()]
        .filter((s) => !Number.isNaN(layout.high[s]![index]!))
        .sort((a, b) => layout.high[a]![index]! - layout.high[b]![index]!)
    const go = (index: number): Focus => {
      const at = focus?.at ?? null
      const keep = at !== null && !Number.isNaN(layout.high[at]![index]!)
      return { index, at: keep ? at : (order(index)[0] ?? null) }
    }
    if (!focus) return go(move === 'end' || move === 'left' ? count - 1 : 0)
    if (move === 'home') return go(0)
    if (move === 'end') return go(count - 1)
    if (move === 'left') return go(Math.max(0, focus.index - 1))
    if (move === 'right') return go(Math.min(count - 1, focus.index + 1))
    const list = order(focus.index)
    const next = list.indexOf(focus.at ?? -1) + (move === 'up' ? -1 : 1)
    return { index: focus.index, at: list[Math.min(Math.max(next, 0), list.length - 1)] ?? null }
  }

  const tip = ({ index, at }: Focus): Tip => {
    const value = (s: number) => shown[s]!.data[index] ?? null
    const sorted = [...shown.keys()].sort((a, b) => (value(b) ?? -Infinity) - (value(a) ?? -Infinity))
    let rows = sorted.slice(0, ROWS)
    if (at !== null && !rows.includes(at)) rows = [...rows.slice(0, -1), at]
    const { showTotal } = props.extras
    const parts = showTotal === false ? [] : sorted.filter((s) => (showTotal || layout.stacks[s]) && !shown[s]!.previous && !shown[s]!.leftOutOfTotal)
    const total = parts.reduce((sum, s) => sum + (value(s) ?? 0), 0)
    // Values of two axes do not add up.
    const adds = parts.length > 1 && !percent && new Set(parts.map((s) => shown[s]!.axis ?? 0)).size === 1
    const compared = shown.some(({ previous }) => previous)
    const detail = at === null ? undefined : props.detail?.(visible[at]!, index)
    const more = sorted.length - rows.length
    return {
      title: axis.title(index, false) + (index >= incompleteFrom ? ' (in progress)' : ''),
      rows: rows.map((s) => {
        const { label, slot, color, previous } = shown[s]!
        const text = formatValue(value(s), shown[s]!.format ?? format, { locale })
        const whole = previous ? null : wholeOf(s, index)
        const share = whole ? ` (${formatShare((value(s) ?? 0) / whole, locale)})` : ''
        const swatch: SwatchSpec = { slot, color, kind: layout.kinds[s] === 'line' ? 'line' : 'fill', previous }
        return {
          key: `${s}`,
          label: previous ? `${label} (previous)` : label,
          value: text + share,
          swatch,
          active: s === at,
        }
      }),
      notes: [
        ...(more > 0 ? [`${more} more`] : []),
        ...(adds ? [`Total ${formatValue(total, shown[parts[0]!]!.format ?? format, { locale })}`] : []),
        ...(detail ? [detail] : []),
        ...(compared ? [`Previous: ${axis.title(index, true)}`] : []),
        ...goals.map((goal) => `${goal.label}: ${formatValue(goal.value, axes?.[0]?.format ?? format, { locale })}`),
        ...annotations.filter((mark) => mark.index === index).map((mark) => `Note: ${mark.text}`),
      ],
    }
  }

  const anchorY = ({ index, at }: Focus) => {
    const y = at === null ? NaN : layout.high[at]![index]!
    return Number.isNaN(y) ? (layout.top + layout.bottom) / 2 : y
  }

  const overlay = (focus: Focus) => {
    const { index, at } = focus
    const x = layout.x(index)
    if (at === null && layout.isBand) return null
    if (at !== null && layout.kinds[at] === 'bar') {
      if (Number.isNaN(layout.high[at]![index]!)) return null
      const from = layout.low[at]![index]!
      const to = layout.high[at]![index]!
      return (
        <rect
          x={layout.barX(at, index) - 1}
          y={Math.min(from, to) - 1}
          width={layout.barWidth + 2}
          height={Math.abs(from - to) + 2}
          rx={4}
          fill="none"
          stroke="var(--color-text)"
          strokeWidth={1.5}
        />
      )
    }
    const dots = shown.length <= 12 ? [...shown.keys()].filter((s) => layout.kinds[s] !== 'bar') : at === null ? [] : [at]
    return (
      <>
        <line x1={x} x2={x} y1={layout.top} y2={layout.bottom} stroke="var(--color-muted)" />
        {at !== null && shown.length > 1 && !layout.stacks[at] && (
          <path d={outline(layout.high[at]!.subarray(0, shown[at]!.previous ? count : incompleteFrom), layout.x, smooth)} fill="none" stroke={colorOf(shown[at]!)} strokeWidth={3} />
        )}
        {dots.map((s) =>
          Number.isNaN(layout.high[s]![index]!) ? null : (
            <path
              key={s}
              d={slotMarker(shown[s]!.slot)}
              transform={`translate(${x} ${layout.high[s]![index]!}) scale(${s === at ? 1.4 : 1})`}
              fill={colorOf(shown[s]!)}
              stroke="var(--color-surface)"
              strokeWidth={2}
              paintOrder="stroke"
            />
          ),
        )}
      </>
    )
  }

  /** The periods between two places. */
  const zoom = (from: number, to: number) => {
    const at = (x: number) => (layout.isBand ? ((x - layout.left) / (layout.right - layout.left)) * count - 0.5 : ((x - layout.left) / (layout.right - layout.left)) * (count - 1))
    const [first, last] = [Math.max(0, Math.ceil(at(from) - 0.25)), Math.min(count - 1, Math.floor(at(to) + 0.25))]
    if (first <= last) onZoom?.(first, last)
  }

  const { onPick } = props
  const pick = useCallback(({ index, at }: Focus) => at !== null && onPick?.(visible[at]!, index), [onPick, visible])
  const groups = new Map<number, SeriesMark[]>()
  annotations.forEach((mark) => groups.set(mark.index, [...(groups.get(mark.index) ?? []), mark]))
  const isHidden = annotationStyle === 'hover' && !isInside
  if (markSlot && near !== null && near < count && !groups.has(near)) groups.set(near, [])
  return (
    <div
      className="chart-with-marks"
      onPointerMove={(event) => {
        const { left } = event.currentTarget.getBoundingClientRect()
        // On a mark it stays, or a wide one would jump away from under the mouse.
        if (!(event.target instanceof Element && event.target.closest('[data-mark]'))) setNear(hit(event.clientX - left, layout.bottom)?.index ?? null)
      }}
      onPointerEnter={() => setIsInside(true)}
      onPointerLeave={() => {
        setNear(null)
        setIsInside(false)
      }}
      // For those who come with the Tab key.
      onFocus={() => setIsInside(true)}
      onBlur={() => setIsInside(false)}
    >
      <Plot<Focus>
        label={`${props.title}. ${summary(axis, shown, format, locale)}`}
        width={width}
        height={height}
        source={`${count} ${visible.join()}`}
        hit={hit}
        step={(focus, move) => {
          const next = step(focus, move)
          if (next) setNear(next.index)
          return next
        }}
        tip={tip}
        anchor={(focus) => ({ x: layout.x(focus.index), y: anchorY(focus) })}
        overlay={overlay}
        onPick={onPick ? pick : undefined}
        onDrag={onZoom && count > 1 ? zoom : undefined}
        dragArea={layout}
      >
        <canvas ref={canvas} style={{ width, height }} aria-hidden="true" />
      </Plot>
      {annotationStyle === 'lines' &&
        [...groups].map(([index, marks]) => marks.length > 0 && <span key={index} className="chart-note-line" aria-hidden="true" style={{ left: layout.x(index), top: layout.top, height: layout.bottom - layout.top }} />)}
      {!isHidden &&
        [...groups].map(([index, marks]) =>
          markSlot ? (
            <span key={index} data-mark className="chart-mark" style={{ left: layout.x(index), top: layout.bottom + 25 + tilt }}>
              {markSlot(index, axis.title(index, false), marks.map(({ note }) => note))}
            </span>
          ) : (
            <AnnotationBadge
              key={index}
              x={layout.x(index)}
              y={layout.bottom + 27 + tilt}
              plotTop={layout.top - layout.bottom - 27 - tilt}
              title={axis.title(index, false)}
              texts={marks.map(({ text }) => text)}
              shift={layout.x(index) / width}
            />
          ),
        )}
    </div>
  )
}

function outline(values: Float64Array, x: (index: number) => number, smooth: boolean): string {
  let path = ''
  const add = (letter: string) => (...numbers: number[]) => (path += letter + numbers.map((one) => one.toFixed(1)).join(' '))
  const pen = { moveTo: add('M'), lineTo: add('L'), bezierCurveTo: add('C') }
  const slopes = smooth ? slopesOf(values, x) : undefined
  values.forEach((y, index) => {
    if (Number.isNaN(y)) return
    if (index > 0 && !Number.isNaN(values[index - 1]!)) lead(pen, values, x, index - 1, index, slopes)
    else pen.moveTo(x(index), y)
  })
  return path
}

function summary(axis: SeriesAxis, series: ChartSeries[], format: ValueFormat, locale: string | undefined): string {
  if (!axis.count) return 'No data.'
  const names = series.slice(0, 3).map(({ label, data, format: own }) => {
    const last = data.findLast((value) => value !== null)
    return `${label}: last value ${formatValue(last, own ?? format, { locale })}`
  })
  const more = series.length > 3 ? `, and ${series.length - 3} more series` : ''
  return `${axis.title(0, false)} to ${axis.title(axis.count - 1, false)}. ${names.join(', ')}${more}.`
}

function AnnotationBadge({
  x,
  y,
  plotTop,
  title,
  texts,
  shift,
}: {
  x: number
  y: number
  plotTop: number
  title: string
  texts: string[]
  /** 0 at the left edge, 1 at the right, so that the text stays inside. */
  shift: number
}) {
  const [open, setOpen] = useState(false)
  return (
    <span style={{ position: 'absolute', left: x, top: y }}>
      {open && (
        <svg
          width="2"
          height={-plotTop}
          style={{ position: 'absolute', left: -1, top: plotTop, pointerEvents: 'none' }}
          aria-hidden="true"
          data-no-export
        >
          <path d={`M1 0V${-plotTop}`} stroke="var(--color-muted)" />
        </svg>
      )}
      <button
        type="button"
        className="chart-annotation"
        aria-label={`Note, ${title}: ${texts.join('; ')}`}
        aria-expanded={open}
        onPointerEnter={() => setOpen(true)}
        onPointerLeave={() => setOpen(false)}
        onFocus={() => setOpen(true)}
        onBlur={() => setOpen(false)}
      >
        {texts.length > 1 ? texts.length : 'i'}
      </button>
      {open && (
        <span className="chart-note" role="tooltip" style={{ transform: `translateX(-${shift * 100}%)` }}>
          <span style={{ color: 'var(--color-muted)' }}>{title}</span>
          {texts.map((text, index) => (
            <span key={index}>{text}</span>
          ))}
        </span>
      )}
    </span>
  )
}
