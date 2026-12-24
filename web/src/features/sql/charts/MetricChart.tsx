import { ArrowDown, ArrowUp } from 'lucide-react'
import { useId } from 'react'

import { type ChartProps, formatValue, type ValueFormat } from '@/charts'
import { cell } from '@/charts/core/csv'
import { textWidth } from '@/charts/core/measure'
import { Frame } from '@/charts/ui/Frame'

import { colorLook, type MetricSettings } from '../looks'
import { type Metric, writeChange } from './data'

/** PostHog's own, unless somebody chooses others. */
export const INCREASE = '#388600'
export const DECREASE = '#db3707'

const cssOf = (color: string | undefined, usual: string) => {
  const { slot, color: own } = colorLook(color ?? usual)
  return own ?? (slot === undefined ? usual : `var(--chart-${(slot % 8) + 1})`)
}

/** A large number, how much it has changed from the first point to the last, and the way there. */
export function MetricChart({ metric, settings, format, labels, ...chart }: ChartProps & { metric: Metric; settings: MetricSettings; format: ValueFormat; labels: readonly string[] }) {
  const id = useId()
  const { value, points, change } = metric
  const { summary = 'latest', showChange = true, colorByDirection = false } = settings
  const text = formatValue(value, format)
  const isUp = (change ?? 0) >= 0
  const pill = cssOf(isUp ? settings.changeIncreaseColor : settings.changeDecreaseColor, isUp ? INCREASE : DECREASE)
  const line = colorByDirection ? cssOf(isUp ? settings.lineIncreaseColor : settings.lineDecreaseColor, isUp ? INCREASE : DECREASE) : 'var(--chart-1)'
  const Arrow = isUp ? ArrowUp : ArrowDown
  return (
    <Frame
      chart={chart}
      empty={value === null}
      table={() => ({ columns: ['Point', chart.title], rows: points.map((point, index) => [cell(labels[index] ?? String(index + 1)), cell(point, formatValue(point, format))]) })}
    >
      {(width, height) => {
        const size = Math.max(18, Math.min(56, height * 0.25, (12 * (width - 96)) / (textWidth(text) * 1.12)))
        const tall = Math.max(24, height - size * 1.2 - 36)
        const known = points.filter((point) => point !== null)
        const [low, high] = [Math.min(...known), Math.max(...known)]
        const x = (index: number) => 2 + (points.length > 1 ? index / (points.length - 1) : 0.5) * (width - 4)
        const y = (point: number) => (high === low ? tall / 2 : tall - 3 - ((point - low) / (high - low)) * (tall - 6))
        const drawn = points.flatMap((point, index) => (point === null ? [] : [`${x(index).toFixed(1)} ${y(point).toFixed(1)}`]))
        return (
          <div className="flex h-full flex-col">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <span className="leading-tight font-semibold" style={{ fontSize: size }}>
                {text}
              </span>
              {showChange && change !== null && (
                <span title="Comparing the first point to the latest point." className="inline-flex items-center gap-0.5 rounded-sm border px-1.5 py-0.5 text-xs font-medium tabular-nums" style={{ color: `light-dark(${pill}, color-mix(in srgb, ${pill} 55%, white))` }}>
                  {change !== 0 && <Arrow size={12} aria-hidden />}
                  {writeChange(change)}
                  <span className="sr-only"> from the first point to the latest</span>
                </span>
              )}
            </div>
            {summary !== 'latest' && <div className="text-xs text-muted">{summary === 'total' ? 'Total' : 'Avg'}</div>}
            {drawn.length > 1 && (
              <svg width={width} height={tall} className="mt-auto" aria-hidden="true">
                <defs>
                  <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0" stopColor={line} stopOpacity="0.25" />
                    <stop offset="1" stopColor={line} stopOpacity="0" />
                  </linearGradient>
                </defs>
                <path d={`M${drawn.join('L')}L${drawn.at(-1)!.split(' ')[0]} ${tall}L${drawn[0]!.split(' ')[0]} ${tall}Z`} fill={`url(#${id})`} />
                <path d={`M${drawn.join('L')}`} stroke={line} strokeWidth="2" fill="none" />
              </svg>
            )}
          </div>
        )
      }}
    </Frame>
  )
}
