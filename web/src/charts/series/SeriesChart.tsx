import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { cell, type TableData } from '../core/csv'
import { formatShare, formatValue } from '../core/format'
import { schedule, useHidden } from '../core/hooks'
import { textWidth } from '../core/measure'
import { repaint } from '../core/png'
import { slotColor, slotMarker } from '../core/slots'
import { readTheme, useThemeVersion } from '../core/theme'
import type { Tick } from '../core/time'
import type { ChartProps, GoalLine, LegendProps, ValueFormat, ValueRange } from '../types'
import { Frame } from '../ui/Frame'
import { Legend } from '../ui/Legend'
import { Plot, type Move, type Tip } from '../ui/Plot'
import type { SwatchSpec } from '../ui/Swatch'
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
}

/** More to see in a chart of series, all off unless asked for. */
export interface SeriesExtras {
  /** Writes the values at their points. */
  showValues?: boolean
  range?: ValueRange | undefined
  /** Names of the axes. */
  names?: AxisNames | undefined
  /** A straight line through each line. */
  trends?: boolean
  /** The mean of so many periods, for each line. */
  average?: number | undefined
  /** A band around each line, which would hold its mean in so many percent of cases. */
  confidence?: number | undefined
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
  const {
    series,
    axis,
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
  const kind = display === 'line' ? 'line' : 'fill'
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
          return cell(value, formatValue(value, format, { locale }))
        }),
      ]),
    }
  }

  const nonPositive = log && !stacked && !percent && series.some((one) => one.data.some((v) => v !== null && v <= 0))
  return (
    <Frame
      chart={props}
      table={table}
      empty={axis.count === 0 || series.every(({ data }) => data.every((value) => value === null))}
      legend={
        showLegend && (
          <Legend
            items={entries.map(({ key, label, slot }) => ({
              key,
              label,
              swatch: { slot, kind },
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
  extras: SeriesExtras
}

function Drawing(props: DrawingProps) {
  const { series, visible, axis, display, stacked, percent, log, goals, annotations } = props
  const { format, locale, highlight, width, height } = props
  const { showValues = false, range, names, trends = false, average, confidence } = props.extras
  const canvas = useRef<HTMLCanvasElement>(null)
  const themeVersion = useThemeVersion()
  const shown = useMemo(() => visible.map((s) => series[s]!), [series, visible])
  const footer = annotations.length ? 22 : 0
  const isStacked = stacked || percent
  const { count, ticks, incompleteFrom } = axis
  // Straight lines have no meaning on a log scale, and a stack has no line of its own.
  const canOverlay = display !== 'bar' && !isStacked && !log
  const overlays = useMemo(
    () =>
      !canOverlay
        ? NONE
        : shown.flatMap(({ data, previous }, s): Overlay[] => [
            ...(confidence ? [{ series: s, kind: 'band' as const, ...confidenceBand(data, confidence / 100) }] : []),
            ...(trends ? [{ series: s, kind: 'trend' as const, data: trendLine(data, previous ? count : incompleteFrom) }] : []),
            ...(average ? [{ series: s, kind: 'average' as const, data: movingAverage(data, average) }] : []),
          ]),
    [canOverlay, shown, trends, average, confidence, count, incompleteFrom],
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
        ticks: (x) => ticks(x, measure),
        range,
        overlays,
        names,
        showValues,
      }),
    [shown, count, display, stacked, percent, log, goals, format, locale, width, height, footer, ticks, range, overlays, names, showValues],
  )
  const valueText = useCallback(
    (s: number, index: number) => {
      const value = shown[s]!.data[index] ?? 0
      if (!percent) return formatValue(value, format, { locale })
      const size = shown.reduce((sum, one) => sum + (one.previous ? 0 : Math.abs(one.data[index] ?? 0)), 0)
      return formatShare(size ? value / size : 0, locale)
    },
    [shown, percent, format, locale],
  )
  useEffect(
    () =>
      schedule(() => {
        const element = canvas.current
        if (!element?.parentElement) return
        const theme = readTheme(element.parentElement)
        const input = { layout, series: shown, count, display, stacked: isStacked, incompleteFrom, highlight, names, valueText: showValues ? valueText : undefined }
        drawSeries(element, width, height, theme, input)
        repaint.set(element, (scale) => {
          const copy = document.createElement('canvas')
          drawSeries(copy, width, height, theme, input, scale)
          return copy
        })
      }),
    [layout, shown, count, display, isStacked, incompleteFrom, highlight, names, showValues, valueText, width, height, themeVersion],
  )

  const hit = (x: number, y: number): Focus | null => {
    if (!count || x < layout.left - 12 || x > layout.right + 12 || y > layout.bottom + 24) return null
    const span = layout.right - layout.left
    const raw = display === 'bar' ? ((x - layout.left) / span) * count - 0.5 : ((x - layout.left) / span) * (count - 1)
    const index = Math.min(count - 1, Math.max(0, Math.round(raw)))
    return { index, at: nearestSeries(layout, display, index, x, y) }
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
    const total = isStacked ? sorted.reduce((sum, s) => sum + (shown[s]!.previous ? 0 : (value(s) ?? 0)), 0) : 0
    const size = percent ? shown.reduce((sum, one) => sum + (one.previous ? 0 : Math.abs(one.data[index] ?? 0)), 0) : 0
    const compared = shown.some(({ previous }) => previous)
    const detail = at === null ? undefined : props.detail?.(visible[at]!, index)
    const more = sorted.length - rows.length
    return {
      title: axis.title(index, false) + (index >= incompleteFrom ? ' (in progress)' : ''),
      rows: rows.map((s) => {
        const { label, slot, previous } = shown[s]!
        const text = formatValue(value(s), format, { locale })
        const share = percent && !previous && size ? ` (${formatShare((value(s) ?? 0) / size, locale)})` : ''
        const swatch: SwatchSpec = { slot, kind: display === 'line' ? 'line' : 'fill', previous }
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
        ...(isStacked && shown.length > 1 && !percent ? [`Total ${formatValue(total, format, { locale })}`] : []),
        ...(detail ? [detail] : []),
        ...(compared ? [`Previous: ${axis.title(index, true)}`] : []),
        ...goals.map((goal) => `${goal.label}: ${formatValue(goal.value, format, { locale })}`),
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
    if (display === 'bar') {
      if (at === null || Number.isNaN(layout.high[at]![index]!)) return null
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
    const dots = shown.length <= 12 ? [...shown.keys()] : at === null ? [] : [at]
    return (
      <>
        <line x1={x} x2={x} y1={layout.top} y2={layout.bottom} stroke="var(--color-muted)" />
        {at !== null && shown.length > 1 && !isStacked && (
          <path d={outline(layout.high[at]!.subarray(0, shown[at]!.previous ? count : incompleteFrom), layout.x)} fill="none" stroke={slotColor(shown[at]!.slot)} strokeWidth={3} />
        )}
        {dots.map((s) =>
          Number.isNaN(layout.high[s]![index]!) ? null : (
            <path
              key={s}
              d={slotMarker(shown[s]!.slot)}
              transform={`translate(${x} ${layout.high[s]![index]!}) scale(${s === at ? 1.4 : 1})`}
              fill={slotColor(shown[s]!.slot)}
              stroke="var(--color-surface)"
              strokeWidth={2}
              paintOrder="stroke"
            />
          ),
        )}
      </>
    )
  }

  const { onPick } = props
  const pick = useCallback(({ index, at }: Focus) => at !== null && onPick?.(visible[at]!, index), [onPick, visible])
  const groups = new Map<number, string[]>()
  annotations.forEach(({ index, text }) => groups.set(index, [...(groups.get(index) ?? []), text]))
  return (
    <>
      <Plot<Focus>
        label={`${props.title}. ${summary(axis, shown, format, locale)}`}
        width={width}
        height={height}
        source={`${count} ${visible.join()}`}
        hit={hit}
        step={step}
        tip={tip}
        anchor={(focus) => ({ x: layout.x(focus.index), y: anchorY(focus) })}
        overlay={overlay}
        onPick={onPick ? pick : undefined}
      >
        <canvas ref={canvas} style={{ width, height }} aria-hidden="true" />
      </Plot>
      {[...groups].map(([index, texts]) => (
        <AnnotationBadge
          key={index}
          x={layout.x(index)}
          y={layout.bottom + 27}
          plotTop={layout.top - layout.bottom - 27}
          title={axis.title(index, false)}
          texts={texts}
          shift={layout.x(index) / width}
        />
      ))}
    </>
  )
}

function outline(values: Float64Array, x: (index: number) => number): string {
  let open = false
  let path = ''
  values.forEach((y, index) => {
    if (!Number.isNaN(y)) path += `${open ? 'L' : 'M'}${x(index).toFixed(1)} ${y.toFixed(1)}`
    open = !Number.isNaN(y)
  })
  return path
}

function summary(axis: SeriesAxis, series: ChartSeries[], format: ValueFormat, locale: string | undefined): string {
  if (!axis.count) return 'No data.'
  const names = series.slice(0, 3).map(({ label, data }) => {
    const last = data.findLast((value) => value !== null)
    return `${label}: last value ${formatValue(last, format, { locale })}`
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
