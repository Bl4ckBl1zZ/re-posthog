import { useMemo } from 'react'
import { breakdownLabel, formatValue } from './core/format'
import { hasBreakdown } from './series/trends'
import { TimeSeriesChart, type TimeSeriesChartProps } from './TimeSeriesChart'
import type { FunnelTrendResult, TrendPoint } from './types'

export interface FunnelTrendPoint extends Omit<TrendPoint, 'result'> {
  result: FunnelTrendResult
}

export interface FunnelTrendChartProps
  extends Omit<
    TimeSeriesChartProps,
    'results' | 'format' | 'stacked' | 'percent' | 'cumulative' | 'display' | 'detail' | 'onPointClick'
  > {
  results: readonly FunnelTrendResult[]
  onPointClick?: (point: FunnelTrendPoint) => void
}

/** Conversion rate over time. */
export function FunnelTrendChart({ results, onPointClick, ...props }: FunnelTrendChartProps) {
  const text = (value: number | undefined) => formatValue(value, undefined, { locale: props.locale })
  const named = useMemo(() => {
    const broken = hasBreakdown(results)
    return results.map((result) => ({
      ...result,
      order: result.order ?? 0,
      label: result.label ?? (broken ? breakdownLabel(result.breakdown_value) : 'Conversion'),
    }))
  }, [results])
  return (
    <TimeSeriesChart
      {...props}
      results={named}
      format={{ kind: 'percentage' }}
      detail={(series, index) => {
        const { reached_from_step_count: from, reached_to_step_count: to } = results[series]!
        return from && to ? `${text(to[index])} of ${text(from[index])}` : undefined
      }}
      {...(onPointClick
        ? { onPointClick: (point: TrendPoint) => onPointClick({ ...point, result: results[point.resultIndex]! }) }
        : {})}
    />
  )
}
