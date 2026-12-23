import { DEFAULT_LOCALE } from './core/format'
import { bucketTitle, parseBuckets } from './core/time'
import { HeatTable } from './HeatTable'
import { seriesNames } from './series/trends'
import type { ChartProps, Interval, TimeProps, TrendPoint, TrendResult, ValueFormat, WeekResult } from './types'

export interface WeekHeatmapProps extends ChartProps {
  result: WeekResult
  format?: ValueFormat
  /** 0 is Sunday, 1 is Monday. Default 1. */
  weekStart?: 0 | 1
}

const HOURS = Array.from({ length: 24 }, (_, hour) => hour)

/** At which hours of the week something happens. */
export function WeekHeatmap({ result, format, weekStart = 1, ...chart }: WeekHeatmapProps) {
  const { locale = DEFAULT_LOCALE } = chart
  const cells = new Map(result.data.map(({ row, column, value }) => [`${row} ${column}`, value]))
  const ofDay = new Map(result.rowAggregations.map(({ row, value }) => [row, value]))
  const ofHour = new Map(result.columnAggregations.map(({ column, value }) => [column, value]))
  // Days are 1 to 7 from Monday. 1 January 2024 was one.
  const days = HOURS.slice(0, 7).map((index) => ((index + (weekStart === 0 ? 6 : 0)) % 7) + 1)
  const name = new Intl.DateTimeFormat(locale, { weekday: 'long', timeZone: 'UTC' })
  const text = { ...(format && { format }) }
  return (
    <HeatTable
      {...chart}
      name="Day"
      sortable={false}
      columns={[...HOURS.map((hour) => ({ label: `${hour}`.padStart(2, '0'), ...text })), { label: 'All day', plain: true, ...text }]}
      rows={
        result.data.length === 0
          ? []
          : [
              ...days.map((day) => ({
                label: name.format(Date.UTC(2024, 0, day)),
                values: [...HOURS.map((hour) => cells.get(`${day} ${hour}`) ?? 0), ofDay.get(day) ?? 0],
              })),
              // One person can come on several days, so these are not always the sums.
              { label: 'All days', plain: true, values: [...HOURS.map((hour) => ofHour.get(hour) ?? 0), result.allAggregations] },
            ]
      }
    />
  )
}

export interface PeriodHeatmapProps extends ChartProps, TimeProps {
  results: readonly TrendResult[]
  interval: Interval
  format?: ValueFormat
  onPointClick?: (point: TrendPoint) => void
}

const previous = ({ compare_label }: TrendResult) => compare_label === 'previous'

/** Periods by series, for many series that would hide each other as lines. */
export function PeriodHeatmap({ results, interval, format, onPointClick, timezone, weekStart, computedAt: _, ...chart }: PeriodHeatmapProps) {
  const { labels } = seriesNames(results)
  const days = results[0]?.days ?? []
  const buckets = parseBuckets(days, timezone)
  return (
    <HeatTable
      {...chart}
      name="Period"
      columns={results.map((result, index) => ({ label: `${labels[index] ?? ''}${previous(result) ? ' (previous)' : ''}`,
        ...(format && { format }),
      }))}
      rows={buckets.map((bucket, period) => ({
        label: bucketTitle(bucket, interval, timezone, weekStart, chart.locale),
        values: results.map(({ data }) => data[period] ?? null),
      }))}
      {...(onPointClick && {
        onCellClick: ({ row, column, value }) => {
          const result = results[column]
          if (result) onPointClick({ result, resultIndex: column, index: row, day: result.days[row] ?? null, value })
        },
      })}
    />
  )
}
