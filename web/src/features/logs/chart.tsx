import { type CSSProperties, useMemo } from 'react'

import { type Interval, TimeSeriesChart, type TrendResult } from '@/charts'

import type { Bar } from './api'

function intervalOf(days: string[]): Interval {
  const step = days.length > 1 ? Date.parse(days[1]!) - Date.parse(days[0]!) : 60_000
  if (step < 60_000) return 'second'
  if (step < 3_600_000) return 'minute'
  return step < 86_400_000 ? 'hour' : 'day'
}

/** What a level or a state means has its own colour, whichever of them are there. */
const COLOURS: Record<string, string> = {
  trace: 'light-dark(#a3a3ad, #74747f)',
  debug: 'light-dark(#6a4ce2, #9887ef)',
  info: 'light-dark(#257de0, #338ced)',
  ok: 'light-dark(#257de0, #338ced)',
  warn: 'light-dark(#f2a600, #d28e05)',
  error: 'light-dark(#ec4647, #eb6263)',
  fatal: 'light-dark(#8c1d18, #ffb4ab)',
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
      const one = series.get(name) ?? { label: name, data: days.map(() => 0), days, count: 0, order: order.indexOf(name) }
      one.data[index.get(bar.time)!]! += bar.count
      one.count += bar.count
      series.set(name, one)
    }
    if (series.size === 0) return [{ label: 'None', data: days.map(() => 0), days, count: 0 }]
    return [...series.values()].sort((a, b) => (a.order ?? 0) - (b.order ?? 0))
  }, [bars, by, order])
  // Charts colour their series by position.
  const colours = results.flatMap(({ label }, position) => {
    const colour = COLOURS[label]
    return colour ? [[`--chart-${position + 1}`, colour]] : []
  })
  return (
    <div style={Object.fromEntries(colours) as CSSProperties}>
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
    </div>
  )
}
