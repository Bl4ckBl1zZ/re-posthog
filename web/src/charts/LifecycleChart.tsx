import { useMemo } from 'react'
import { SeriesChart } from './series/SeriesChart'
import { seriesKey } from './series/trends'
import { useTimeAxis } from './series/useTimeAxis'
import type { ChartProps, Interval, LegendProps, LifecycleResult, TimeProps, TrendPoint } from './types'

export interface LifecycleChartProps extends ChartProps, TimeProps, LegendProps {
  results: readonly LifecycleResult[]
  interval: Interval
  onPointClick?: (point: TrendPoint) => void
}

/** Stacking order, and a fixed look per state that was checked for colour-blind readers. */
const STATES = [
  { status: 'returning', label: 'Returning', slot: 0 },
  { status: 'resurrecting', label: 'Resurrecting', slot: 2 },
  { status: 'new', label: 'New', slot: 6 },
  { status: 'dormant', label: 'Dormant', slot: 1 },
] as const

/** Growth above the line, loss below it. */
export function LifecycleChart({
  results,
  interval,
  timezone,
  weekStart,
  computedAt,
  onPointClick,
  ...rest
}: LifecycleChartProps) {
  const states = useMemo(
    () =>
      STATES.flatMap((state) => {
        const index = results.findIndex(({ status }) => status === state.status)
        return index < 0 ? [] : [{ ...state, index, result: results[index]! }]
      }),
    [results],
  )
  const series = useMemo(
    () =>
      states.map(({ status, label, slot, result }) => ({ key: seriesKey({ order: result.order ?? 0, breakdown_value: status }), label, slot, data: result.data, previous: false })),
    [states],
  )
  const time = { timezone, ...(weekStart === undefined ? {} : { weekStart }), ...(computedAt ? { computedAt } : {}) }
  const { axis } = useTimeAxis(results[0]?.days ?? [], undefined, interval, time, rest.locale)
  return (
    <SeriesChart
      legend
      {...rest}
      series={series}
      axis={axis}
      display="bar"
      stacked
      onPick={
        onPointClick &&
        ((state, index) => {
          const { result, index: resultIndex } = states[state]!
          onPointClick({ result, resultIndex, index, day: result.days[index] ?? null, value: result.data[index] ?? null })
        })
      }
    />
  )
}
