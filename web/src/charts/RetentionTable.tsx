import { use, useMemo, useState } from 'react'
import { cell } from './core/csv'
import { formatValue } from './core/format'
import { heat } from './core/heat'
import { ChartIcons } from './core/icons'
import { meanRetention, readRetention } from './retention'
import type { ChartProps, Interval, RetentionResult, TimeProps, ValueFormat } from './types'
import { Frame } from './ui/Frame'

export interface RetentionPoint {
  result: RetentionResult
  /** Position in `results`. */
  cohort: number
  /** Periods after the cohort's own; 0 is the cohort itself. */
  period: number
  count: number
}

export interface RetentionProps extends ChartProps, TimeProps {
  results: readonly RetentionResult[]
  interval: Interval
  /** What a percentage is of: the whole cohort (default) or the period before. */
  reference?: 'total' | 'previous'
  /** Average over cohorts: each counts the same (default, as in PostHog), or by its size. `none`: the table has no row for it. */
  mean?: 'simple' | 'weighted' | 'none'
  /** The number of the first period, 0 or 1. Default 0. */
  start?: number
  /** Names for breakdown values. PostHog's result only has the id of a cohort. */
  breakdownNames?: Readonly<Record<string, string>>
  /** For queries that sum or average a property. */
  format?: ValueFormat
  onPointClick?: (point: RetentionPoint) => void
}

const PERCENT: ValueFormat = { kind: 'percentage', decimals: 1 }

export function useRetention(props: RetentionProps) {
  const { results, interval, reference = 'total', mean = 'simple', breakdownNames, start = 0 } = props
  const { timezone, weekStart, computedAt, locale } = props
  const [mounted] = useState(() => new Date().toISOString())
  const now = computedAt ?? mounted
  return useMemo(() => {
    const time = { timezone, computedAt: now, ...(weekStart === undefined ? {} : { weekStart }) }
    const retention = readRetention(results, interval, reference, time, locale, breakdownNames, start)
    return { retention, mean: meanRetention(retention, mean === 'none' ? 'simple' : mean) }
  }, [results, interval, reference, mean, breakdownNames, start, timezone, weekStart, now, locale])
}

export function RetentionTable(props: RetentionProps) {
  const { results, onPointClick, locale, format } = props
  const { retention, mean } = useRetention(props)
  const iconOf = use(ChartIcons)
  const pictureOf = (index: number) => cohorts[index]!.group && iconOf?.(results[index]!.breakdown_value)
  const { cohorts, periods, amounts, groups } = retention
  const shape = amounts ? format : PERCENT
  const text = (value: number | null) => formatValue(value, shape, { locale })
  const number = (value: number | null) => formatValue(value, undefined, { locale })
  const all = cohorts.flatMap(({ values }) => (amounts ? values : values.slice(1))).filter((value) => value !== null)
  const max = Math.max(0, ...all)
  const name = (index: number) => {
    const { label, group } = cohorts[index]!
    return group === undefined ? label : `${group.label} · ${label}`
  }
  // The size of a cohort in progress still grows.
  const settled = cohorts.filter(({ incompleteFrom }) => incompleteFrom > 0)
  const hasMean = props.mean !== 'none'
  const inProgress = cohorts.some(({ incompleteFrom, counts }) => incompleteFrom < counts.length)
  return (
    <Frame
      chart={props}
      isTable
      scrolls
      empty={!cohorts.length || cohorts.every(({ size }) => !size)}
      table={() => ({
        columns: ['Cohort', 'Size', ...periods.flatMap((period) => [`${period} (count)`, amounts ? period : `${period} (%)`]), ...(inProgress ? ['In progress from'] : [])],
        rows: cohorts.map(({ size, counts, values, incompleteFrom }, index) => [
          cell(name(index)),
          cell(size),
          ...periods.flatMap((_, period) => [cell(counts[period] ?? null), cell(values[period] ?? null)]),
          ...(inProgress ? [cell(incompleteFrom < counts.length ? periods[incompleteFrom]! : null)] : []),
        ]),
      })}
      notes={[inProgress && (hasMean ? '* Still in progress, not in the average' : '* Still in progress'), hasMean && groups.length > 0 && 'Average over all groups']}
    >
      {() => (
        <table className="chart-table chart-heat" aria-label={props.title}>
          <thead>
            <tr>
              <th scope="col">Cohort</th>
              <th scope="col">Size</th>
              {periods.map((period) => (
                <th key={period} scope="col">
                  {period}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {hasMean && (
              <tr style={{ fontWeight: 600 }}>
                <th scope="row" style={{ fontWeight: 600 }}>
                  Average
                </th>
                <td>{number(settled.length ? settled.reduce((sum, { size }) => sum + size, 0) / settled.length : null)}</td>
                {mean.map((value, period) => (
                  <td key={period}>{text(value)}</td>
                ))}
              </tr>
            )}
            {cohorts.map(({ size, counts, values, incompleteFrom }, cohort) => (
              <tr key={cohort}>
                <th scope="row" title={name(cohort)}>
                  {onPointClick && size > 0 ? (
                    <button type="button" className="chart-clip" onClick={() => onPointClick({ result: results[cohort]!, cohort, period: 0, count: size })}>
                      {pictureOf(cohort)}
                      {name(cohort)}
                    </button>
                  ) : (
                    <span className="chart-clip">
                      {pictureOf(cohort)}
                      {name(cohort)}
                    </span>
                  )}
                </th>
                <td>{number(size)}</td>
                {periods.map((period, index) => {
                  const count = counts[index] ?? null
                  // Before its time has come, a cell is empty and not 0%.
                  if (count === null) return <td key={period} />
                  const value = values[index] ?? null
                  const shown = text(value) + (index >= incompleteFrom ? '*' : '')
                  const hint = `${name(cohort)}, ${period}: ${number(count)} of ${number(size)}`
                  return (
                    <td key={period} title={hint} style={amounts || index > 0 ? heat(value, 0, max) : undefined}>
                      {onPointClick ? (
                        <button
                          type="button"
                          aria-label={`${hint}, ${shown}`}
                          onClick={() => onPointClick({ result: results[cohort]!, cohort, period: index, count })}
                        >
                          {shown}
                        </button>
                      ) : (
                        shown
                      )}
                    </td>
                  )
                })}
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Frame>
  )
}
