import { useMemo } from 'react'
import { formatValue } from './core/format'
import { plainAxis } from './series/plainAxis'
import { SeriesChart, type SeriesExtras } from './series/SeriesChart'
import { toSeries } from './series/trends'
import type { ChartProps, Interval, LegendProps, StickinessResult } from './types'

export interface StickinessPoint {
  result: StickinessResult
  resultIndex: number
  /** Number of active periods. */
  days: number
  value: number
}

export interface StickinessChartProps extends ChartProps, LegendProps, Pick<SeriesExtras, 'showValues'> {
  results: readonly StickinessResult[]
  interval: Interval
  /** Share of all persons in the series (default), or their number. */
  unit?: 'percent' | 'count'
  /**
   * The query ran in cumulative mode: `data` already counts who was active in this
   * many periods or more. Only changes the words, and those only without `labels`.
   */
  cumulative?: boolean
  display?: 'line' | 'bar' | 'area'
  /** Areas on top of each other. */
  stacked?: boolean
  /** Curves instead of straight lines between the points. */
  smooth?: boolean
  onPointClick?: (point: StickinessPoint) => void
}

export function StickinessChart({
  results,
  interval,
  unit = 'percent',
  cumulative = false,
  onPointClick,
  ...rest
}: StickinessChartProps) {
  const series = useMemo(() => {
    const shaped = results.map((result) => {
      const share = (n: number) => (result.count ? (n / result.count) * 100 : 0)
      return unit === 'count' ? result : { ...result, data: result.data.map(share) }
    })
    return toSeries(shaped)
  }, [results, unit])
  const longest = results.reduce<StickinessResult | undefined>(
    (most, result) => (result.days.length > (most?.days.length ?? 0) ? result : most),
    undefined,
  )
  const words = longest?.days.map(
    (n, index) =>
      longest.labels?.[index] ?? `${n} ${interval}${n === 1 ? '' : 's'}${cumulative ? ' or more' : ''}`,
  )
  const text = JSON.stringify(words ?? [])
  const axis = useMemo(() => plainAxis(`Active ${interval}s`, JSON.parse(text) as string[]), [text, interval])
  return (
    <SeriesChart
      {...rest}
      series={series}
      axis={axis}
      format={{ kind: unit === 'percent' ? 'percentage' : 'numeric' }}
      detail={
        unit === 'percent'
          ? (s, index) => `${formatValue(results[s]?.data[index], undefined, { locale: rest.locale })} persons`
          : undefined
      }
      onPick={
        onPointClick &&
        ((resultIndex, index) => {
          const result = results[resultIndex]!
          onPointClick({ result, resultIndex, days: result.days[index] ?? index + 1, value: result.data[index] ?? 0 })
        })
      }
    />
  )
}
