import { type ChartProps, formatShare, formatValue, type TrendResult, type ValueFormat } from '@/charts'
import { cell } from '@/charts/core/csv'
import { useHidden } from '@/charts/core/hooks'
import { textWidth } from '@/charts/core/measure'
import { colorOf } from '@/charts/core/slots'
import { Frame } from '@/charts/ui/Frame'
import { Legend } from '@/charts/ui/Legend'
import { type Mark, MarkPlot } from '@/charts/ui/Plot'

import type { PieSettings } from '../looks'
import { Message } from './parts'

const THICK = 40
/** So many parts have a legend without being asked. */
export const FEW = 12

/** One bar, divided into the shares of a whole. */
export function ProportionBar({ parts, settings, format, legend, ...chart }: ChartProps & { parts: readonly TrendResult[]; settings: Pick<PieSettings, 'showTotal' | 'valueDisplay'>; format: ValueFormat; legend?: boolean }) {
  const all = parts
    .filter(({ count }) => count > 0)
    .map(({ label, count, look }, index) => ({ key: label, label: look?.label ?? label, count, slot: look?.slot ?? index, color: look?.color }))
  const hidden = useHidden(all.map(({ key }) => key), undefined, undefined)
  if (all.length === 0) return <Message>Proportion bars require at least one positive value.</Message>
  const shown = all.filter(({ key }) => !hidden.has(key))
  const total = shown.reduce((sum, { count }) => sum + count, 0)
  const hasTotal = settings.showTotal !== false
  const text = (count: number) => (settings.valueDisplay === 'percentage' ? formatShare(count / total) : formatValue(count, format))
  return (
    <Frame
      chart={{ ...chart, legendPosition: chart.legendPosition ?? 'bottom', height: Math.min(chart.height ?? 120, 120) }}
      legend={(legend ?? all.length <= FEW) && <Legend hidden={hidden} items={all.map(({ key, label, slot, color }) => ({ key, label, swatch: { slot, color, kind: 'fill' } }))} />}
      table={() => ({ columns: ['Name', 'Value', 'Share'], rows: shown.map(({ label, count }) => [cell(label), cell(count, formatValue(count, format)), cell(count / total, formatShare(count / total))]) })}
    >
      {(width, height) => {
        const top = hasTotal ? Math.max(32, (height - THICK) / 2 + 8) : (height - THICK) / 2
        let at = 0
        const places = shown.map((part) => {
          const wide = (part.count / total) * width
          const place = { part, x: at, wide }
          at += wide
          return place
        })
        const marks = places.map(({ part, x, wide }): Mark => ({
          x,
          y: top,
          width: Math.max(1, wide),
          height: THICK,
          tip: () => ({ title: part.label, rows: [{ key: 'value', label: 'Value', value: formatValue(part.count, format) }, { key: 'share', label: 'Share', value: formatShare(part.count / total) }] }),
        }))
        return (
          <MarkPlot width={width} height={height} label={`${chart.title}. ${shown.length} parts of ${formatValue(total, format)}.`} marks={marks} pickable={false}>
            <svg width={width} height={height} aria-hidden="true">
              {hasTotal && (
                <text x={0} y={16} style={{ fontSize: 18, fontWeight: 600, fill: 'var(--color-text)' }}>
                  {formatValue(total, format)}
                </text>
              )}
              {places.map(({ part, x, wide }) => {
                const label = text(part.count)
                return (
                  <g key={part.key} data-part>
                    <rect x={x} y={top} width={Math.max(1, wide - (shown.length > 1 ? 1.5 : 0))} height={THICK} fill={colorOf(part)} />
                    {textWidth(label) + 10 < wide && (
                      <text x={x + wide / 2} y={top + THICK / 2} textAnchor="middle" dominantBaseline="central" style={{ fill: '#fff', paintOrder: 'stroke', stroke: 'rgb(0 0 0 / 0.45)', strokeWidth: 2.5 }}>
                        {label}
                      </text>
                    )}
                  </g>
                )
              })}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}
