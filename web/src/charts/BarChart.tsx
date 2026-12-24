import { useId, useMemo, type ReactNode } from 'react'
import { cell, type TableData } from './core/csv'
import { formatTicks, formatValue } from './core/format'
import { useHidden, type Hidden } from './core/hooks'
import { textWidth, truncate } from './core/measure'
import { linearScale, logScale } from './core/scale'
import { colorOf, PREVIOUS_ALPHA } from './core/slots'
import { queryKey, seriesKey, seriesNames } from './series/trends'
import type { AxisLook, ChartProps, LegendProps, TrendPoint, TrendResult, ValueFormat, ValueTextLook } from './types'
import { Frame } from './ui/Frame'
import { Legend } from './ui/Legend'
import { MarkPlot, type Mark } from './ui/Plot'
import { slotFill, Textures } from './ui/Swatch'

/** The two axes of horizontal bars. */
export interface FlatAxes {
  /** The one at the bottom, with the numbers. It always starts at zero. */
  values: Omit<AxisLook, 'range'> & { border?: boolean | undefined }
  /** The one at the left. */
  names: { name?: string | undefined; labels?: boolean | undefined; border?: boolean | undefined }
}

export interface BarChartProps extends ChartProps, LegendProps {
  /** One bar per result, from `aggregated_value`, or `count` without it. */
  results: readonly TrendResult[]
  /** Default horizontal, which has room for long names. */
  orientation?: 'horizontal' | 'vertical'
  format?: ValueFormat
  /** For horizontal bars, which have none otherwise. The bars then fill the height. */
  axes?: FlatAxes | undefined
  /** The part between bars that stays empty, from 0 to 1. Only with `axes`. */
  barGap?: number | undefined
  /** Writes the values at the bars, for results that do not say so themselves. Default true. */
  showValues?: boolean
  valueLook?: ValueTextLook | undefined
  onPointClick?: (point: TrendPoint) => void
}

const measure = (text: string) => textWidth(text)
const THICKNESS = 20

export const totalOf = ({ aggregated_value, count }: TrendResult): number | null =>
  aggregated_value === undefined ? count : aggregated_value

/** Ranked values. Bars of one query share a colour, since their names tell them apart. */
export function BarChart({ results, orientation = 'horizontal', format, axes, barGap = 0.2, showValues = true, valueLook, onPointClick, ...props }: BarChartProps) {
  const { locale } = props
  const id = useId()
  const { labels, queries } = useMemo(() => {
    const names = seriesNames(results)
    return { labels: names.labels, queries: [...names.queries] }
  }, [results])
  const slotOf = (result: TrendResult) => result.look?.slot ?? queries.findIndex(([key]) => key === queryKey(result))

  // A row is a value and, below it, its previous period. Either can be missing.
  const rows = useMemo(() => {
    const byKey = new Map<string, { key: string; index?: number; previous?: number }>()
    for (const [index, result] of results.entries()) {
      const key = seriesKey(result)
      const row = byKey.get(key) ?? { key }
      if (result.compare_label === 'previous') row.previous = index
      else row.index = index
      byKey.set(key, row)
    }
    return [...byKey.values()].map((row) => ({ ...row, any: (row.index ?? row.previous)! }))
  }, [results])
  const compared = rows.some(({ previous }) => previous !== undefined)
  const hidden = useHidden(
    rows.map(({ key }) => key),
    props.hidden,
    props.onHiddenChange,
  )
  const visible = rows.filter(({ key }) => !hidden.has(key))
  // The legend is about whole series, but what is hidden is kept per value, as in the other charts.
  const keysOf = (query: string) => rows.filter(({ any }) => queryKey(results[any]!) === query).map(({ key }) => key)
  const isHidden = (query: string) => keysOf(query).every(hidden.has)
  const off = rows.filter(({ key }) => hidden.has(key)).map(({ key }) => key)
  const bySeries: Hidden = {
    has: isHidden,
    set: hidden.set,
    toggle: (query) => {
      const keys = keysOf(query)
      hidden.set(isHidden(query) ? off.filter((key) => !keys.includes(key)) : [...new Set([...off, ...keys])])
    },
    only: (query) => {
      const others = rows.map(({ key }) => key).filter((key) => !keysOf(query).includes(key))
      hidden.set(!isHidden(query) && others.every(hidden.has) ? [] : others)
    },
  }
  // Values hidden in another chart, which this legend cannot show again one by one.
  const single = rows.filter(({ key, any }) => hidden.has(key) && !isHidden(queryKey(results[any]!))).length
  const showLegend = props.legend ?? queries.length > 1
  const lost = queries.length > 1 ? single : off.length
  const text = (index: number | undefined) =>
    formatValue(valueOf(index), (index === undefined ? undefined : results[index]!.look?.format) ?? format, { locale })
  const valueOf = (index: number | undefined) => (index === undefined ? null : totalOf(results[index]!))

  const hasValue = (index: number | undefined) => (index === undefined ? undefined : results[index]!.look?.showValues) ?? showValues
  const fillOf = (index: number) => colorOf({ slot: slotOf(results[index]!), color: results[index]!.look?.color })

  const seriesOf = (result: TrendResult) => queries.find(([key]) => key === queryKey(result))![1]

  const table = (): TableData => ({
    columns: ['Name', 'Value', ...(compared ? ['Previous period'] : [])],
    rows: rows.map(({ any, index, previous }) => [
      cell(labels[any]!),
      cell(valueOf(index), text(index)),
      ...(compared ? [cell(valueOf(previous), text(previous))] : []),
    ]),
  })

  return (
    <Frame
      chart={props}
      table={table}
      empty={rows.every(({ index, previous }) => valueOf(index) === null && valueOf(previous) === null)}
      legend={
        (showLegend || lost > 0) && (
          <>
            {showLegend && (
              <Legend
                items={queries.map(([key, label], slot) => ({
                  key,
                  label,
                  swatch: { slot, color: results.find((result) => queryKey(result) === key)?.look?.color, kind: 'fill' },
                }))}
                hidden={bySeries}
              />
            )}
            {lost > 0 && (
              <button type="button" onClick={() => hidden.set([])}>
                Show {lost} hidden
              </button>
            )}
          </>
        )
      }
      notes={[compared && 'Faded: previous period']}
    >
      {(width, height) => {
        const flat = orientation === 'horizontal'
        const values = visible.flatMap(({ index, previous }) =>
          [index, previous].map((i) => valueOf(i) ?? 0),
        )
        const min = Math.min(0, ...values)
        const max = Math.max(0, ...values)
        const bars = compared ? 2 : 1
        const marks: Mark[] = []
        const shapes: { d: string; fill: string; faded: boolean }[] = []
        const add = (index: number, faded: boolean, box: Pick<Mark, 'x' | 'y' | 'width' | 'height'>, d: string) => {
          const result = results[index]!
          shapes.push({ d, fill: slotFill(id, slotOf(result), result.look?.color), faded })
          marks.push({
            ...box,
            tip: () => ({
              title: labels[index]! + (faded ? ' (previous)' : ''),
              rows: [{ key: 'value', label: seriesOf(result), value: text(index) }],
            }),
            pick: () =>
              onPointClick?.({ result, resultIndex: index, index: null, day: null, value: totalOf(result) }),
          })
        }
        let content: ReactNode
        let grid: ReactNode = null
        let size: { width: number; height: number }
        if (flat) {
          const foot = axes ? 24 + (axes.values.name ? 16 : 0) : 0
          const pitch = axes ? Math.max(bars * 16 + 8, (height - foot) / Math.max(1, visible.length)) : 10 + bars * (THICKNESS - (bars - 1) * 6)
          const space = axes ? pitch * Math.min(0.9, Math.max(0, barGap)) : 10
          const names = visible.map(({ any }) => (axes?.names.labels === false ? '' : truncate(labels[any]!, Math.min(260, width * 0.35), measure)))
          const left = Math.max(0, ...names.map(measure)) + 12 + (axes?.names.name ? 18 : 0)
          const valueRoom = Math.max(0, ...visible.map(({ index }) => (hasValue(index) ? (measure(text(index)) * (valueLook?.size ?? 12)) / 12 : 0))) + 12
          const tall = Math.max(visible.length * pitch, 1)
          size = { width, height: Math.max(tall + foot, height) }
          const [start, end] = [left + (min < 0 ? valueRoom : 0), Math.max(width - valueRoom, left + 20)]
          const most = Math.max(1, Math.floor(width / 90))
          const own = results[0]?.look?.format ?? format
          const above = values.filter((value) => value > 0)
          const scale = !axes ? null : axes.values.log ? logScale(Math.min(...above) * 0.999, Math.max(...above), start, end, most) : linearScale(min, max, start, end, most, own)
          const x = scale ? scale.at : barScale(min, max, start, end)
          const zero = scale ? scale.base : x(0)
          if (axes && scale) {
            const floor = size.height - foot
            const tickText = formatTicks(scale.ticks, own, locale)
            grid = (
              <>
                {scale.ticks.map((tick, index) => (
                  <g key={tick}>
                    {axes.values.grid !== false && <path d={`M${Math.round(x(tick)) + 0.5} 0V${floor}`} stroke="var(--chart-grid)" />}
                    {axes.values.labels !== false && (
                      <text className="muted" x={x(tick)} y={floor + 15} textAnchor="middle">
                        {tickText[index]}
                      </text>
                    )}
                  </g>
                ))}
                {axes.values.border !== false && <path d={`M${left} ${Math.round(floor) - 0.5}H${end}`} stroke="var(--chart-axis)" />}
                {axes.names.border !== false && <path d={`M${Math.round(zero) + 0.5} 0V${floor}`} stroke="var(--chart-axis)" />}
                {axes.values.name && (
                  <text className="muted" x={(start + end) / 2} y={size.height - 5} textAnchor="middle">
                    {axes.values.name}
                  </text>
                )}
                {axes.names.name && (
                  <text className="muted" transform={`translate(12 ${floor / 2}) rotate(-90)`} textAnchor="middle">
                    {axes.names.name}
                  </text>
                )}
              </>
            )
          }
          content = visible.map(({ any, index, previous }, row) => {
            const y = row * pitch + space / 2
            const thick = (pitch - space) / bars - (bars - 1)
            ;[index, previous].forEach((i, bar) => {
              const value = valueOf(i)
              if (i === undefined || value === null) return
              const from = zero
              const to = x(value)
              // A log scale has no place for it.
              if (Number.isNaN(to)) return
              const top = y + bar * (thick + 2)
              const box = { x: Math.min(from, to), y: top, width: Math.max(1, Math.abs(to - from)), height: thick }
              add(i, bar === 1, { ...box, x: 0, width }, barPath(box, value < 0 ? 'left' : 'right'))
              marks[marks.length - 1]!.anchor = { x: to, y: top + thick / 2 }
            })
            const value = valueOf(index) ?? 0
            return (
              <g key={any}>
                <text x={left - 10} y={y + (pitch - space) / 2} textAnchor="end" dominantBaseline="central">
                  {names[row]}
                </text>
                {!hasValue(index) || Number.isNaN(x(value)) ? null : valueLook ? (
                  <ValueText look={valueLook} text={text(index)} fill={fillOf(any)} from={zero} to={x(value)} y={y + thick / 2} />
                ) : (
                  <text
                    className="muted"
                    x={x(value) + (value < 0 ? -6 : 6)}
                    y={y + thick / 2}
                    textAnchor={value < 0 ? 'end' : 'start'}
                    dominantBaseline="central"
                  >
                    {text(index)}
                  </text>
                )}
              </g>
            )
          })
        } else {
          const ticks = linearScale(min, max, 0, 1, Math.max(1, Math.floor(height / 60)), format)
          const tickText = formatTicks(ticks.ticks, format, locale)
          const left = Math.max(...tickText.map(measure)) + 10
          const pitch = Math.max(bars * 14 + 8, (width - left - 8) / Math.max(1, visible.length))
          const full = Math.max(width, Math.ceil(left + pitch * visible.length + 8))
          const slanted = visible.some(({ any }) => measure(labels[any]!) > pitch - 8) && pitch < 70
          // The body scrolls sideways when bars do not fit; its scrollbar needs room too.
          const bottom = height - (slanted ? 78 : 24) - (full > width ? 14 : 0)
          const y = linearScale(min, max, bottom, 18, Math.max(1, Math.floor(height / 60)), format)
          size = { width: full, height: height - (full > width ? 14 : 0) }
          grid = y.ticks.map((tick, index) => (
            <g key={tick}>
              <path
                d={`M${left} ${Math.round(y.at(tick)) + 0.5}H${full - 8}`}
                stroke={tick === 0 ? 'var(--chart-axis)' : 'var(--chart-grid)'}
              />
              <text className="muted" x={left - 8} y={y.at(tick)} textAnchor="end" dominantBaseline="central">
                {tickText[index]}
              </text>
            </g>
          ))
          content = (
            <>
              {visible.map(({ any, index, previous }, column) => {
                const middle = left + (column + 0.5) * pitch
                const thick = Math.min(24, (pitch * 0.8) / bars - 2)
                ;[index, previous].forEach((i, bar) => {
                  const value = valueOf(i)
                  if (i === undefined || value === null) return
                  const start = middle + (bar - bars / 2) * (thick + 2) + 1
                  const top = Math.min(y.base, y.at(value))
                  const box = { x: start, y: top, width: thick, height: Math.max(1, Math.abs(y.at(value) - y.base)) }
                  const hit = { x: middle - pitch / 2 + (bar * pitch) / bars, y: 0, width: pitch / bars, height: bottom }
                  add(i, bar === 1, hit, barPath(box, value < 0 ? 'down' : 'up'))
                  marks[marks.length - 1]!.anchor = { x: start + thick, y: y.at(value) }
                })
                const value = valueOf(index) ?? 0
                const label = text(index)
                return (
                  <g key={any}>
                    {slanted ? (
                      <text textAnchor="end" transform={`translate(${middle + 4} ${bottom + 14}) rotate(-40)`}>
                        {truncate(labels[any]!, Math.min(92, (middle - 4) / 0.77), measure)}
                      </text>
                    ) : (
                      <text x={middle} y={bottom + 17} textAnchor="middle">
                        {truncate(labels[any]!, pitch - 8, measure)}
                      </text>
                    )}
                    {bars === 1 && hasValue(index) && measure(label) < pitch - 2 && (
                      <text className="muted" x={middle} y={y.at(value) + (value < 0 ? 14 : -5)} textAnchor="middle">
                        {label}
                      </text>
                    )}
                  </g>
                )
              })}
            </>
          )
        }
        return (
          <MarkPlot
            {...size}
            label={`${props.title}. ${visible.length} bars.`}
            marks={marks}
            pickable={!!onPointClick}
            overlay={(index) => <path d={shapes[index]!.d} fill="none" stroke="var(--color-text)" strokeWidth={1.5} />}
          >
            <svg {...size} aria-hidden="true">
              <Textures id={id} slots={results.map(slotOf)} />
              {grid}
              {shapes.map(({ d, fill, faded }, index) => (
                <path key={index} d={d} fill={fill} opacity={faded ? PREVIOUS_ALPHA : 1} />
              ))}
              {content}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}

/** A value at the end of a horizontal bar, or in it. */
function ValueText({ look, text, fill, from, to, y }: { look: ValueTextLook; text: string; fill: string; from: number; to: number; y: number }) {
  const { size = 12, rotation = 0, background = false } = look
  const wide = (measure(text) * size) / 12 + 8
  const isIn = look.position === 'center' && Math.abs(to - from) >= wide
  const x = isIn ? (from + to) / 2 : to + (to < from ? -1 : 1) * (wide / 2 + 2)
  return (
    <g transform={`translate(${x} ${y}) rotate(${rotation})`}>
      {background && <rect data-value-box x={-wide / 2} y={-size / 2 - 2} width={wide} height={size + 4} rx={3} fill={look.backgroundColor ?? fill} />}
      <text textAnchor="middle" dominantBaseline="central" style={{ fontSize: size, fill: look.color ?? (background ? 'var(--color-surface)' : 'var(--color-text)') }}>
        {text}
      </text>
    </g>
  )
}

function barScale(min: number, max: number, from: number, to: number) {
  const span = max - min || 1
  return (value: number) => from + ((value - min) / span) * (to - from)
}

/** A bar with a rounded end away from the baseline. */
export function barPath(
  { x, y, width, height }: { x: number; y: number; width: number; height: number },
  end: 'up' | 'down' | 'left' | 'right',
): string {
  const r = Math.min(4, width / 2, height / 2)
  const right = x + width
  const bottom = y + height
  const n = (...values: number[]) => values.map((value) => value.toFixed(1)).join(' ')
  switch (end) {
    case 'up':
      return `M${n(x, bottom)}V${n(y + r)}Q${n(x, y, x + r, y)}H${n(right - r)}Q${n(right, y, right, y + r)}V${n(bottom)}z`
    case 'down':
      return `M${n(x, y)}V${n(bottom - r)}Q${n(x, bottom, x + r, bottom)}H${n(right - r)}Q${n(right, bottom, right, bottom - r)}V${n(y)}z`
    case 'right':
      return `M${n(x, y)}H${n(right - r)}Q${n(right, y, right, y + r)}V${n(bottom - r)}Q${n(right, bottom, right - r, bottom)}H${n(x)}z`
    case 'left':
      return `M${n(right, y)}H${n(x + r)}Q${n(x, y, x, y + r)}V${n(bottom - r)}Q${n(x, bottom, x + r, bottom)}H${n(right)}z`
  }
}
