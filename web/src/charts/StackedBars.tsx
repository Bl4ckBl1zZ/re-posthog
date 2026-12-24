import { useId, useMemo } from 'react'
import { cell } from './core/csv'
import { breakdownLabel, formatShare, formatValue } from './core/format'
import { useHidden } from './core/hooks'
import { textWidth, truncate } from './core/measure'
import { hasBreakdown, queryKey, seriesKey, seriesNames, single, slots } from './series/trends'
import type { ChartProps, LegendProps, TrendPoint, TrendResult, ValueFormat } from './types'
import { totalOf } from './BarChart'
import { Frame } from './ui/Frame'
import { Legend } from './ui/Legend'
import { MarkPlot, type Mark } from './ui/Plot'
import { slotFill, Textures } from './ui/Swatch'

export interface StackedBarsProps extends ChartProps, LegendProps {
  results: readonly TrendResult[]
  format?: ValueFormat
  /** Every bar as long as the others, so that shares can be compared. */
  percent?: boolean
  onPointClick?: (point: TrendPoint) => void
}

const measure = (text: string) => textWidth(text)
const PITCH = 34

/** A bar for each series, with the values of its breakdown beside each other in it. */
export function StackedBars({ results, format, percent = false, onPointClick, ...props }: StackedBarsProps) {
  const { locale } = props
  const id = useId()
  const isBroken = hasBreakdown(results)
  const look = useMemo(() => slots(results), [results])
  const names = useMemo(() => seriesNames(results), [results])
  // The period before is a bar of its own, below that of its series.
  const bars = useMemo(() => {
    const found = new Map<string, { name: string; isPrevious: boolean; parts: number[] }>()
    results.forEach((result, index) => {
      const isPrevious = result.compare_label === 'previous'
      const key = `${isBroken ? queryKey(result) : 'all'} ${isPrevious}`
      const bar = found.get(key) ?? { name: isBroken ? names.queries.get(queryKey(result))! : 'All', isPrevious, parts: [] }
      bar.parts.push(index)
      found.set(key, bar)
    })
    return [...found.values()]
  }, [results, names, isBroken])
  const keys = [...new Set(results.map(seriesKey))]
  const hidden = useHidden(keys, props.hidden, props.onHiddenChange)
  const value = (index: number) => Math.max(0, totalOf(results[index]!) ?? 0)
  const text = (index: number) => formatValue(totalOf(results[index]!), results[index]!.look?.format ?? format, { locale })
  const partName = (index: number) => results[index]!.look?.label ?? (isBroken ? breakdownLabel(single(results[index]!.breakdown_value)) : names.labels[index]!)
  const shown = bars.map((bar) => ({ ...bar, parts: bar.parts.filter((index) => !hidden.has(seriesKey(results[index]!))) }))
  const sums = shown.map(({ parts }) => parts.reduce((sum, index) => sum + value(index), 0))
  const most = Math.max(0, ...sums)
  const showLegend = props.legend ?? keys.length > 1
  return (
    <Frame
      chart={props}
      table={() => ({
        columns: ['Series', 'Name', 'Value'],
        rows: bars.flatMap(({ name, isPrevious, parts }) => parts.map((index) => [cell(isPrevious ? `${name} (previous)` : name), cell(partName(index)), cell(totalOf(results[index]!), text(index))])),
      })}
      empty={results.every((result) => totalOf(result) === null)}
      legend={
        showLegend && (
          <Legend
            items={keys.map((key) => {
              const index = results.findIndex((result) => seriesKey(result) === key)
              return { key, label: names.labels[index]!, swatch: { slot: look[index]!, color: results[index]!.look?.color, kind: 'fill' } }
            })}
            hidden={hidden}
          />
        )
      }
    >
      {(width, height) => {
        const labels = bars.map(({ name, isPrevious }) => truncate(isPrevious ? `${name} (previous)` : name, Math.min(260, width * 0.35), measure))
        const left = Math.max(0, ...labels.map(measure)) + 12
        const totals = sums.map((sum) => formatValue(sum, format, { locale }))
        const room = Math.max(20, width - left - Math.max(0, ...totals.map(measure)) - 12)
        const size = { width, height: Math.max(height, bars.length * PITCH) }
        const marks: Mark[] = []
        const boxes: { x: number; y: number; width: number; height: number; index: number }[] = []
        shown.forEach(({ name, parts }, row) => {
          const scale = percent ? sums[row]! : most
          let x = left
          for (const index of parts) {
            const wide = scale > 0 ? (value(index) / scale) * room : 0
            if (wide <= 0) continue
            // A line of the surface between the parts.
            const box = { x, y: row * PITCH + 6, width: Math.max(1, wide - 1), height: PITCH - 12 }
            boxes.push({ ...box, index })
            marks.push({
              ...box,
              tip: () => ({ title: name, rows: [{ key: 'value', label: partName(index), value: `${text(index)} (${formatShare(value(index) / sums[row]!, locale)})` }] }),
              pick: () => onPointClick?.({ result: results[index]!, resultIndex: index, index: null, day: null, value: totalOf(results[index]!) }),
            })
            x += wide
          }
        })
        return (
          <MarkPlot
            {...size}
            label={`${props.title}. ${bars.length} bars.`}
            marks={marks}
            pickable={!!onPointClick}
            overlay={(index) => {
              const { index: _result, ...box } = boxes[index]!
              return <rect {...box} fill="none" stroke="var(--color-text)" strokeWidth={1.5} />
            }}
          >
            <svg {...size} aria-hidden="true">
              <Textures id={id} slots={look} />
              {boxes.map(({ index, ...box }) => (
                <rect key={index} {...box} fill={slotFill(id, look[index]!, results[index]!.look?.color)} />
              ))}
              {labels.map((label, row) => (
                <g key={row}>
                  <text x={left - 10} y={(row + 0.5) * PITCH} textAnchor="end" dominantBaseline="central">
                    {label}
                  </text>
                  <text className="muted" x={left + (percent ? (sums[row] ? room : 0) : most > 0 ? (sums[row]! / most) * room : 0) + 6} y={(row + 0.5) * PITCH} dominantBaseline="central">
                    {totals[row]}
                  </text>
                </g>
              ))}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}
