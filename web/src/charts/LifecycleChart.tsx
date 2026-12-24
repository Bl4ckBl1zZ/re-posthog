import { useCallback, useMemo } from 'react'
import { formatValue } from './core/format'
import { SeriesChart, type SeriesExtras } from './series/SeriesChart'
import { seriesKey } from './series/trends'
import { useTimeAxis } from './series/useTimeAxis'
import type { ChartProps, Interval, LegendProps, LifecycleResult, TimeProps, TrendPoint } from './types'

export interface LifecycleChartProps extends ChartProps, TimeProps, LegendProps, Pick<SeriesExtras, 'showValues'> {
  results: readonly LifecycleResult[]
  interval: Interval
  /** The states on top of each other. Default true. */
  stacked?: boolean
  /** The share of each state at its bar. Dormant ones are measured against those who were active before. */
  showPercentages?: boolean
  onZoom?: ((from: string, to: string) => void) | undefined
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
  stacked = true,
  showValues = false,
  showPercentages = false,
  onZoom,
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
  const { locale } = rest
  const valueText = useCallback(
    (state: number, index: number) => {
      const value = states[state]!.result.data[index] ?? 0
      const text = formatValue(value, undefined, { locale })
      const at = value < 0 ? index - 1 : index
      const active = states.reduce((sum, { result }) => sum + Math.max(0, result.data[at] ?? 0), 0)
      if (active === 0) return value < 0 || showValues ? text : ''
      const share = `${Math.round((Math.abs(value) / active) * 100)}%`
      return showValues ? `${text} (${share})` : share
    },
    [states, showValues, locale],
  )
  const days = results[0]?.days ?? []
  const time = { timezone, ...(weekStart === undefined ? {} : { weekStart }), ...(computedAt ? { computedAt } : {}) }
  const { axis } = useTimeAxis(days, undefined, interval, time, rest.locale)
  return (
    <SeriesChart
      legend
      {...rest}
      series={series}
      axis={axis}
      display="bar"
      stacked={stacked}
      showValues={showValues || showPercentages}
      valueText={showPercentages ? valueText : undefined}
      onZoom={onZoom && ((from, to) => onZoom(days[from]!, days[to]!))}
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
