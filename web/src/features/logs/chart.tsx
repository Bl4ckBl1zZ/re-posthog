import { useMemo } from 'react'

import { type Interval, TimeSeriesChart, type TrendResult } from '@/charts'

import type { Bar } from './api'

function intervalOf(days: string[]): Interval {
  const step = days.length > 1 ? Date.parse(days[1]!) - Date.parse(days[0]!) : 60_000
  if (step < 60_000) return 'second'
  if (step < 3_600_000) return 'minute'
  return step < 86_400_000 ? 'hour' : 'day'
}

/** Bars over time, one colour for each of `order` that is there. */
export function VolumeChart({
  title,
  bars,
  by,
  order,
  timezone,
  loading,
}: {
  title: string
  bars: Bar[]
  by: 'severity' | 'status'
  order: readonly string[]
  timezone: string
  loading: boolean
}) {
  const results = useMemo(() => {
    const days = [...new Set(bars.map(({ time }) => time))]
    const index = new Map(days.map((day, position) => [day, position]))
    const series = new Map<string, TrendResult & { data: number[] }>()
    for (const bar of bars) {
      const name = bar[by] ?? ''
      if (bar.count === 0) continue
      const one = series.get(name) ?? { label: name, breakdown_value: name, data: days.map(() => 0), days, count: 0, order: order.indexOf(name) }
      one.data[index.get(bar.time)!]! += bar.count
      one.count += bar.count
      series.set(name, one)
    }
    if (series.size === 0) return [{ label: 'None', data: days.map(() => 0), days, count: 0 }]
    return [...series.values()].sort((a, b) => (a.order ?? 0) - (b.order ?? 0))
  }, [bars, by, order])
  return (
    <TimeSeriesChart
      title={title}
      results={results}
      interval={intervalOf(results[0]!.days)}
      timezone={timezone}
      display="bar"
      stacked
      height={140}
      toolbar={false}
      loading={loading}
    />
  )
}
