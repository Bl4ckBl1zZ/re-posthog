import { useMemo } from 'react'
import { formatValue } from './core/format'
import { meanRetention } from './retention'
import { useRetention, type RetentionProps } from './RetentionTable'
import type { ChartSeries } from './series/layout'
import { plainAxis } from './series/plainAxis'
import { SeriesChart, type SeriesExtras } from './series/SeriesChart'
import { seriesKey } from './series/trends'
import type { GoalLine, LegendProps, ValueFormat } from './types'

export interface RetentionCurvesProps extends RetentionProps, LegendProps, Pick<SeriesExtras, 'trends' | 'smooth'> {
  /** One line per cohort, or only the average. With a breakdown the default is one average per group. */
  show?: 'cohorts' | 'average'
  /** Only this period, from 0: how it changes from cohort to cohort. */
  period?: number | undefined
  /** The average next to the lines of the cohorts. */
  withAverage?: boolean
  goalLines?: readonly GoalLine[]
}

const PERCENT: ValueFormat = { kind: 'percentage' }

/** `cohorts`: whose value stands at each place. Averages are nobody's. */
type Curve = ChartSeries & { cohorts?: (number | undefined)[] }

export function RetentionCurves({ show, goalLines, period, withAverage = false, ...props }: RetentionCurvesProps) {
  const { retention, mean } = useRetention(props)
  const { onPointClick, results } = props
  const { cohorts, periods, groups, amounts } = retention
  const isOnePeriod = period !== undefined && period < periods.length
  const mode = isOnePeriod ? 'period' : (show ?? (groups.length ? 'average' : 'cohorts'))
  const dates = useMemo(() => [...new Map(cohorts.map(({ date, label }) => [date, label]))], [cohorts])
  const series = useMemo((): Curve[] => {
    // Cohorts end at different periods, so the unfinished one is left out here.
    const finished = (cohort: number | undefined, index: number) => {
      const own = cohort === undefined ? undefined : cohorts[cohort]
      return own && index < own.incompleteFrom ? (own.values[index] ?? null) : null
    }
    if (mode === 'period') {
      const lines: { key: string; label: string; slot?: number | undefined }[] = groups.length ? groups : [{ key: seriesKey({ order: 0 }), label: periods[period!]! }]
      return lines.map(({ key, label, slot: chosen }, place) => {
        const slot = chosen ?? place
        const members = dates.map(([date]) => {
          const place = cohorts.findIndex((cohort) => cohort.date === date && (!groups.length || cohort.group?.key === key))
          return place < 0 ? undefined : place
        })
        return { key, label, slot, data: members.map((cohort) => finished(cohort, period!)), previous: false, cohorts: members }
      })
    }
    const average = (slot: number): Curve => ({ key: seriesKey({ order: 0 }), label: 'Average', slot, data: mean, previous: false })
    if (mode === 'average') {
      if (!groups.length) return [average(0)]
      return groups.map(({ key, label, slot: chosen }, place) => {
        const slot = chosen ?? place
        const members = { ...retention, cohorts: cohorts.filter((cohort) => cohort.group?.key === key) }
        const data = meanRetention(members, props.mean === 'none' ? 'simple' : props.mean)
        return { key, label, slot, data, previous: false }
      })
    }
    const curves = cohorts.map(({ label, group, date }, cohort): Curve => ({
      // By date, so that the same cohort stays hidden when the range moves on.
      key: JSON.stringify([group?.key ?? null, date]),
      label: group === undefined ? label : `${group.label} · ${label}`,
      slot: cohort,
      data: periods.map((_, index) => finished(cohort, index)),
      previous: false,
      cohorts: periods.map(() => cohort),
    }))
    return withAverage && !groups.length ? [...curves, average(curves.length)] : curves
  }, [mode, period, withAverage, groups, dates, mean, cohorts, periods, retention, props.mean])
  const axis = useMemo(
    () => (mode === 'period' ? plainAxis('Cohort', dates.map(([, label]) => label)) : plainAxis('Period', periods)),
    [mode, dates, periods],
  )
  const unfinished = cohorts.some(({ incompleteFrom, counts }) => incompleteFrom < counts.length)
  const count = (value: number | null | undefined) => formatValue(value, undefined, { locale: props.locale })
  const periodAt = (index: number) => (mode === 'period' ? period! : index)
  return (
    <SeriesChart
      {...props}
      series={series}
      axis={axis}
      goals={goalLines}
      format={amounts ? props.format : PERCENT}
      detail={(s, index) => {
        const cohort = cohorts[series[s]?.cohorts?.[index] ?? -1]
        return cohort && `${count(cohort.counts[periodAt(index)])} of ${count(cohort.size)}`
      }}
      notes={[unfinished && 'Periods still in progress are left out']}
      onPick={
        onPointClick && mode !== 'average'
          ? (s, index) => {
              const cohort = series[s]!.cohorts?.[index]
              if (cohort === undefined) return
              const at = periodAt(index)
              onPointClick({ result: results[cohort]!, cohort, period: at, count: cohorts[cohort]!.counts[at] ?? 0 })
            }
          : undefined
      }
    />
  )
}
