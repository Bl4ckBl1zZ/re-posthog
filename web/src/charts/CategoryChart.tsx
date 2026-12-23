import { useMemo } from 'react'
import { textWidth, truncate } from './core/measure'
import type { Display } from './series/layout'
import { plainAxis } from './series/plainAxis'
import { SeriesChart, type SeriesExtras } from './series/SeriesChart'
import { toSeries } from './series/trends'
import type { ChartProps, GoalLine, LegendProps, TrendResult, ValueFormat } from './types'

export interface CategoryChartProps extends ChartProps, LegendProps, SeriesExtras {
  /** One line or set of bars each. `data` has a value for each of `labels`. */
  results: readonly TrendResult[]
  labels: readonly string[]
  /** What the labels are, for the table. */
  name: string
  /** Default bar. */
  display?: Display
  stacked?: boolean
  percent?: boolean
  log?: boolean
  goalLines?: readonly GoalLine[]
  format?: ValueFormat
}

const measure = (text: string) => textWidth(text)

/** Several values for each of some names, such as orders and refunds by country. */
export function CategoryChart({ results, labels, name, display = 'bar', goalLines, ...rest }: CategoryChartProps) {
  const series = useMemo(() => toSeries(results), [results])
  const axis = useMemo(() => {
    const axis = plainAxis(name, labels)
    return { ...axis, ticks: plainAxis(name, labels.map((label) => truncate(label, 140, measure))).ticks }
  }, [name, labels])
  return <SeriesChart {...rest} display={display} series={series} axis={axis} goals={goalLines} />
}
