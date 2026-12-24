import { useId, useMemo } from 'react'
import { totalOf } from './BarChart'
import { cell } from './core/csv'
import { formatShare, formatValue } from './core/format'
import { useHidden } from './core/hooks'
import { textWidth, truncate } from './core/measure'
import { seriesKey, seriesLabels } from './series/trends'
import type { ChartProps, LegendProps, TrendPoint, TrendResult, ValueFormat } from './types'
import { Frame } from './ui/Frame'
import { Legend } from './ui/Legend'
import { MarkPlot, type Mark } from './ui/Plot'
import { slotFill, Textures } from './ui/Swatch'

export interface PieChartProps extends ChartProps, LegendProps {
  /** One slice per result, from `aggregated_value`, or `count` without it. */
  results: readonly TrendResult[]
  /** A ring with the total in the middle. */
  donut?: boolean
  /** The names of the larger slices beside them. Default true. */
  names?: boolean
  /** Any text beside the slices. Default true. */
  labels?: boolean
  /** The sum of all, in the middle of a ring or below a circle. Default for a ring only. */
  total?: boolean | undefined
  /** The value of each slice in place of its share. */
  showValues?: boolean
  /** Text on the slices instead of beside them: this alone, on those of at least a tenth. In place of `names` and `labels`. */
  inside?: 'names' | 'values' | 'none' | undefined
  format?: ValueFormat
  /** All parts in the order given. Otherwise the largest is first, and the smallest are one part together. */
  every?: boolean
  /** Not called for the slice that groups the smallest values. */
  onPointClick?: (point: TrendPoint) => void
}

const measure = (text: string) => textWidth(text)
/** More slices than this cannot be told apart; the rest becomes one. */
const SLICES = 7
const REST = 'rest'

interface Slice {
  key: string
  label: string
  value: number
  slot: number
  color?: string | undefined
  /** Position in `results`; null for the rest. */
  index: number | null
}

export function PieChart({ results, donut = false, names = true, labels = true, total: hasTotal = donut, showValues = false, inside, every = false, format, onPointClick, ...props }: PieChartProps) {
  const { locale } = props
  const id = useId()
  const values = useMemo(() => {
    const labels = seriesLabels(results)
    const all = results
      .flatMap((result, index) => {
        const value = totalOf(result)
        return result.compare_label === 'previous' || value === null
          ? []
          : [{ key: seriesKey(result), label: labels[index]!, value, index, chosen: result.look?.slot, color: result.look?.color }]
      })
    return every ? all : all.sort((a, b) => b.value - a.value)
  }, [results, every])
  const positive = values.filter(({ value }) => value > 0)
  const left = values.filter(({ value }) => value < 0).length
  const cut = !every && positive.length > SLICES + 1 ? SLICES : positive.length
  const hidden = useHidden(
    [...positive.map(({ key }) => key), REST],
    props.hidden,
    props.onHiddenChange,
  )
  const slices: Slice[] = positive.slice(0, cut).map(({ chosen, ...slice }, slot) => ({ ...slice, slot: chosen ?? slot }))
  // One of these can be hidden in another chart, where it has its own entry.
  const rest = positive.slice(cut).filter(({ key }) => !hidden.has(key))
  if (rest.length) {
    const value = rest.reduce((sum, slice) => sum + slice.value, 0)
    slices.push({ key: REST, label: `${rest.length} smaller values`, value, slot: SLICES, index: null })
  }
  const grouped = rest.length
  const visible = slices.filter(({ key }) => !hidden.has(key))
  const total = visible.reduce((sum, { value }) => sum + value, 0)
  const text = (value: number) => formatValue(value, format, { locale })
  const all = positive.reduce((sum, { value }) => sum + value, 0)

  return (
    <Frame
      chart={props}
      table={() => ({
        columns: ['Name', 'Value', 'Share'],
        rows: seriesLabels(results).flatMap((label, index) => {
          const value = totalOf(results[index]!)
          if (results[index]!.compare_label === 'previous') return []
          const share = value !== null && value > 0 ? value / all : null
          return [[cell(label), cell(value, formatValue(value, format, { locale })), cell(share, formatShare(share, locale))]]
        }),
      })}
      empty={!positive.length}
      legend={
        (props.legend ?? slices.length > 1) && (
          <Legend
            items={slices.map(({ key, label, slot, color }) => ({ key, label, swatch: { slot, color, kind: 'fill' } }))}
            hidden={hidden}
          />
        )
      }
      notes={[
        left > 0 && `${left} negative ${left === 1 ? 'value is' : 'values are'} left out`,
        grouped > 0 && 'The table lists the smaller values',
      ]}
    >
      {(width, whole) => {
        const height = hasTotal && !donut ? Math.max(80, whole - 34) : whole
        const radius = Math.max(20, inside ? Math.min(height, width) / 2 - 6 : Math.min(height / 2 - 22, width / 2 - 90))
        const inner = donut ? radius * 0.62 : 0
        const cx = width / 2
        const cy = height / 2
        let angle = 0
        const arcs = visible.map((slice) => {
          const start = angle
          angle += total ? (slice.value / total) * 2 * Math.PI : 0
          return { slice, start, end: angle, d: arcPath(cx, cy, radius, inner, start, angle) }
        })
        const marks: Mark[] = arcs.map(({ slice, start, end, d }) => {
          const middle = (start + end) / 2
          const at = (radius + inner) / 2
          return {
            x: cx - radius,
            y: cy - radius,
            width: radius * 2,
            height: radius * 2,
            path: d,
            anchor: { x: cx + Math.sin(middle) * at, y: cy - Math.cos(middle) * at },
            contains: (x, y) => {
              const distance = Math.hypot(x - cx, y - cy)
              const turn = (Math.atan2(x - cx, cy - y) + 2 * Math.PI) % (2 * Math.PI)
              return distance <= radius && distance >= inner && turn >= start && turn <= end
            },
            tip: () => ({
              title: slice.label,
              rows: [
                { key: 'value', label: 'Value', value: text(slice.value) },
                { key: 'share', label: 'Share', value: formatShare(slice.value / total, locale) },
              ],
            }),
            pick: () => {
              if (slice.index === null) return
              const result = results[slice.index]!
              onPointClick?.({ result, resultIndex: slice.index, index: null, day: null, value: slice.value })
            },
          }
        })
        return (
          <MarkPlot
            width={width}
            height={whole}
            label={`${props.title}. ${visible.length} parts of ${text(total)}.`}
            marks={marks}
            pickable={!!onPointClick}
          >
            <svg width={width} height={whole} aria-hidden="true">
              <Textures id={id} slots={visible.map(({ slot }) => slot)} />
              {arcs.map(({ slice, d }) => (
                <path
                  key={slice.key}
                  d={d}
                  fill={slotFill(id, slice.slot, slice.color)}
                  stroke="var(--color-surface)"
                  strokeWidth={arcs.length > 1 ? 2 : 0}
                />
              ))}
              {arcs.map(({ slice, start, end }) => {
                // Names beside the larger slices, so colour is not the only key.
                if (!inside && (!labels || end - start < 0.35)) return null
                const middle = (start + end) / 2
                if (inside) {
                  if (inside === 'none' || slice.value / total < 0.1) return null
                  const at = inner + (radius - inner) * 0.72
                  const own = inside === 'names' ? slice.label : showValues ? text(slice.value) : formatShare(slice.value / total, locale)
                  return (
                    <text
                      key={slice.key}
                      x={cx + Math.sin(middle) * at}
                      y={cy - Math.cos(middle) * at}
                      textAnchor="middle"
                      dominantBaseline="central"
                      style={{ fill: '#fff', fontWeight: 600, paintOrder: 'stroke', stroke: 'rgb(0 0 0 / 0.45)', strokeWidth: 2.5 }}
                    >
                      {truncate(own, radius, measure)}
                    </text>
                  )
                }
                const x = cx + Math.sin(middle) * (radius + 8)
                const y = cy - Math.cos(middle) * (radius + 10)
                const right = Math.sin(middle) >= 0
                const share = showValues ? text(slice.value) : formatShare(slice.value / total, locale)
                const room = (right ? width - x : x) - measure(` ${share}`) - 6
                return (
                  <text key={slice.key} x={x} y={y} textAnchor={right ? 'start' : 'end'} dominantBaseline="central">
                    {names && `${truncate(slice.label, Math.max(0, room), measure)} `}
                    {share}
                  </text>
                )
              })}
              {hasTotal && !donut && (
                <text x={cx} y={whole - 14} textAnchor="middle" style={{ fontSize: 24, fontWeight: 600 }}>
                  {text(total)}
                </text>
              )}
              {hasTotal && donut && (
                <text
                  x={cx}
                  y={cy}
                  textAnchor="middle"
                  dominantBaseline="central"
                  style={{ fontSize: Math.min(28, (inner * 2 * 12 * 0.75) / Math.max(1, measure(text(total)))), fontWeight: 600 }}
                >
                  {text(total)}
                </text>
              )}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}

function arcPath(cx: number, cy: number, outer: number, inner: number, start: number, end: number): string {
  // A full circle needs two arcs, because one would start where it ends.
  if (end - start > 2 * Math.PI - 1e-6) {
    const circle = (r: number, turn: 0 | 1) =>
      `M${cx - r} ${cy}a${r} ${r} 0 1 ${turn} ${2 * r} 0a${r} ${r} 0 1 ${turn} ${-2 * r} 0z`
    // The hole turns the other way, which is what makes it a hole.
    return circle(outer, 1) + (inner ? circle(inner, 0) : '')
  }
  const point = (r: number, angle: number) => `${(cx + Math.sin(angle) * r).toFixed(2)} ${(cy - Math.cos(angle) * r).toFixed(2)}`
  const large = end - start > Math.PI ? 1 : 0
  const edge = `M${point(outer, start)}A${outer} ${outer} 0 ${large} 1 ${point(outer, end)}`
  return inner
    ? `${edge}L${point(inner, end)}A${inner} ${inner} 0 ${large} 0 ${point(inner, start)}z`
    : `${edge}L${cx} ${cy}z`
}
