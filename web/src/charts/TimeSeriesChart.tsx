import { useMemo, type ReactNode } from 'react'
import { writeDate } from './core/date-pattern'
import { parseBuckets } from './core/time'
import type { Display } from './series/layout'
import { plainAxis } from './series/plainAxis'
import { SeriesChart, type SeriesExtras } from './series/SeriesChart'
import { cumulate, toSeries } from './series/trends'
import { useTimeAxis } from './series/useTimeAxis'
import type {
  Annotation,
  AnnotationPlace,
  AnnotationStyle,
  ChartProps,
  GoalLine,
  Interval,
  LegendProps,
  TimeProps,
  TrendPoint,
  TrendResult,
  ValueFormat,
} from './types'

export interface TimeSeriesChartProps extends ChartProps, TimeProps, LegendProps, SeriesExtras {
  results: readonly TrendResult[]
  interval: Interval
  /** Default line. */
  display?: Display
  /** Areas and bars on top of each other. */
  stacked?: boolean
  /** Stacked to 100% per period. */
  percent?: boolean
  /**
   * Running total of the values. For unique persons this counts someone again in
   * each period; let the query do it when that matters, and leave this off.
   */
  cumulative?: boolean
  /** Ignored when stacked, because parts of a stack cannot be compared on a log scale. */
  log?: boolean
  goalLines?: readonly GoalLine[]
  annotations?: readonly Annotation[]
  annotationStyle?: AnnotationStyle | undefined
  /** Draws the marks of notes in place of the chart, also below a period without one while the mouse is there. */
  annotationSlot?: ((place: AnnotationPlace) => ReactNode) | undefined
  /** The starts of the first and the last period that somebody dragged over. */
  onZoom?: ((from: string, to: string) => void) | undefined
  format?: ValueFormat
  /** An extra line in the tooltip of one value. */
  detail?: (resultIndex: number, index: number) => string | undefined
  onPointClick?: (point: TrendPoint) => void
}

export function TimeSeriesChart({
  results,
  interval,
  timezone,
  weekStart,
  computedAt,
  cumulative = false,
  goalLines,
  annotations,
  annotationSlot,
  onZoom,
  onPointClick,
  ...rest
}: TimeSeriesChartProps) {
  // In a stack a gap counts as 0, and a running total cannot fall.
  const hold = !!(rest.stacked || rest.percent)
  const series = useMemo(
    () => toSeries(cumulative ? results.map((result) => ({ ...result, data: cumulate(result.data, hold) })) : results),
    [results, cumulative, hold],
  )
  const days = (previous: boolean) =>
    results
      .filter(({ compare_label }) => (compare_label === 'previous') === previous)
      .reduce<string[] | undefined>((longest, { days }) => (days.length > (longest?.length ?? 0) ? days : longest), undefined)
  const previousDays = days(true)
  const own = days(false) ?? previousDays ?? []
  const time = { timezone, ...(weekStart === undefined ? {} : { weekStart }), ...(computedAt ? { computedAt } : {}) }
  const { axis: usual, marks } = useTimeAxis(own, previousDays, interval, time, rest.locale, annotations)
  const pattern = rest.bottomAxis?.dates
  const daysText = own.join('\n')
  const axis = useMemo(() => {
    if (!pattern) return usual
    const labels = parseBuckets(daysText.split('\n'), timezone).map(({ wall }) => writeDate(wall, pattern, rest.locale))
    return { ...usual, ticks: plainAxis('', labels).ticks }
  }, [usual, pattern, daysText, timezone, rest.locale])
  return (
    <SeriesChart
      {...rest}
      series={series}
      axis={axis}
      annotations={marks}
      goals={goalLines}
      markSlot={annotationSlot && ((index, title, notes) => annotationSlot({ day: own[index]!, title, notes }))}
      onZoom={onZoom && ((from, to) => onZoom(own[from]!, own[to]!))}
      onPick={
        onPointClick &&
        ((resultIndex, index) => {
          const result = results[resultIndex]!
          onPointClick({ result, resultIndex, index, day: result.days[index] ?? null, value: result.data[index] ?? null })
        })
      }
    />
  )
}
