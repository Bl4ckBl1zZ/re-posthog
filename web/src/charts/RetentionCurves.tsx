import { useMemo } from 'react'
import { formatValue } from './core/format'
import { meanRetention } from './retention'
import { useRetention, type RetentionProps } from './RetentionTable'
import type { ChartSeries } from './series/layout'
import { plainAxis } from './series/plainAxis'
import { SeriesChart } from './series/SeriesChart'
import { seriesKey } from './series/trends'
import type { GoalLine, LegendProps, ValueFormat } from './types'

export interface RetentionCurvesProps extends RetentionProps, LegendProps {
  /** One line per cohort, or only the average. With a breakdown the default is one average per group. */
  show?: 'cohorts' | 'average'
  goalLines?: readonly GoalLine[]
}

const PERCENT: ValueFormat = { kind: 'percentage' }

export function RetentionCurves({ show, goalLines, ...props }: RetentionCurvesProps) {
  const { retention, mean } = useRetention(props)
  const { onPointClick, results } = props
  const { cohorts, periods, groups, amounts } = retention
  const mode = show ?? (groups.length ? 'average' : 'cohorts')
  const series = useMemo((): (ChartSeries & { cohort: number | null })[] => {
    if (mode === 'average') {
      if (!groups.length) return [{ key: seriesKey({ order: 0 }), label: 'Average', slot: 0, data: mean, previous: false, cohort: null }]
      return groups.map(({ key, label }, slot) => {
        const members = { ...retention, cohorts: cohorts.filter((cohort) => cohort.group?.key === key) }
        const data = meanRetention(members, props.mean)
        return { key, label, slot, data, previous: false, cohort: null }
      })
    }
    return cohorts.map(({ label, group, date, values, incompleteFrom }, cohort) => ({
      // By date, so that the same cohort stays hidden when the range moves on.
      key: JSON.stringify([group?.key ?? null, date]),
      label: group === undefined ? label : `${group.label} · ${label}`,
      slot: cohort,
      // Cohorts end at different periods, so the unfinished one is left out here.
      data: periods.map((_, index) => (index < incompleteFrom ? (values[index] ?? null) : null)),
      previous: false,
      cohort,
    }))
  }, [mode, groups, mean, cohorts, periods, retention, props.mean])
  const axis = useMemo(() => plainAxis('Period', periods), [periods])
  const unfinished = cohorts.some(({ incompleteFrom, counts }) => incompleteFrom < counts.length)
  const count = (value: number | null | undefined) => formatValue(value, undefined, { locale: props.locale })
  return (
    <SeriesChart
      {...props}
      series={series}
      axis={axis}
      goals={goalLines}
      format={amounts ? props.format : PERCENT}
      detail={(s, index) => {
        const cohort = cohorts[series[s]?.cohort ?? -1]
        return cohort && `${count(cohort.counts[index])} of ${count(cohort.size)}`
      }}
      notes={[unfinished && 'Periods still in progress are left out']}
      onPick={
        onPointClick && mode === 'cohorts'
          ? (s, period) => {
              const cohort = series[s]!.cohort!
              onPointClick({ result: results[cohort]!, cohort, period, count: cohorts[cohort]!.counts[period] ?? 0 })
            }
          : undefined
      }
    />
  )
}
