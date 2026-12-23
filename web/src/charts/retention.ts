import { bucketEnd, bucketTitle, parseBuckets } from './core/time'
import { breakdownLabel } from './core/format'
import { hasBreakdown, seriesKey } from './series/trends'
import type { Interval, RetentionResult, TimeProps } from './types'

export interface RetentionGroup {
  /** As in every chart, see `seriesKey`. */
  key: string
  label: string
  /** A colour that somebody chose for it. */
  slot?: number | undefined
}

export interface Cohort {
  label: string
  /** Group of the breakdown; undefined without one. */
  group: RetentionGroup | undefined
  date: string
  size: number
  /** null for periods after the result was computed. */
  counts: (number | null)[]
  /** 0 to 100, or the amount itself when the query sums or averages. */
  values: (number | null)[]
  /** First value whose period has not ended; the length when all have. */
  incompleteFrom: number
}

export interface Retention {
  cohorts: Cohort[]
  /** Day 0, Day 1, ... or for custom brackets Day 0, Day 1-3, ... */
  periods: string[]
  groups: RetentionGroup[]
  /** Values are amounts of a property, not percentages. */
  amounts: boolean
}

export function readRetention(
  results: readonly RetentionResult[],
  interval: Interval,
  reference: 'total' | 'previous',
  { timezone, weekStart, computedAt }: TimeProps,
  locale?: string,
  /** Names to show for breakdown values, such as those of cohorts by their id. */
  names?: Readonly<Record<string, string>>,
  /** The number of the first period. */
  start = 0,
): Retention {
  const now = computedAt === undefined ? Date.now() : Date.parse(computedAt)
  const amounts = results.some(({ values }) => values.some(({ aggregation_value }) => typeof aggregation_value === 'number'))
  const broken = hasBreakdown(results)
  const groups = new Map<string, RetentionGroup>()
  const groupOf = (breakdown_value: string | number | null, slot: number | undefined) => {
    const key = seriesKey({ order: 0, breakdown_value })
    let group = groups.get(key)
    if (!group) {
      group = { key, label: names?.[String(breakdown_value)] ?? breakdownLabel(breakdown_value), slot }
      groups.set(key, group)
    }
    return group
  }
  const cohorts = results.map(({ date, values, breakdown_value, look }): Cohort => {
    const start = parseBuckets([date], timezone)[0]!
    let incompleteFrom = values.length
    let missingFrom = values.length
    for (let index = 0; index < values.length; index++) {
      const end = bucketEnd(start, interval, timezone, lastOffset(values[index]!.label, index) + 1)
      if (end > now && incompleteFrom === values.length) incompleteFrom = index
      if (end > now && index > incompleteFrom) {
        missingFrom = index
        break
      }
    }
    const size = values[0]?.count ?? 0
    const counts = values.map(({ count }, index) => (index < missingFrom ? count : null))
    return {
      label: bucketTitle(start, interval, timezone, weekStart, locale),
      date,
      group: broken ? groupOf(breakdown_value ?? null, look?.slot) : undefined,
      size,
      counts,
      incompleteFrom,
      values: counts.map((count, index) => {
        if (count === null) return null
        if (amounts) return values[index]!.aggregation_value ?? null
        const base = reference === 'total' || index === 0 ? size : (counts[index - 1] ?? 0)
        // Nobody came back in the period before, so nobody can have stayed.
        return base ? (count / base) * 100 : size ? 0 : null
      }),
    }
  })
  const longest = results.reduce<RetentionResult['values']>((most, { values }) => (values.length > most.length ? values : most), [])
  const unit = interval[0]!.toUpperCase() + interval.slice(1)
  return {
    cohorts,
    periods: longest.map(({ label }, index) => (label || `${unit} ${index}`).replace(/\d+/g, (number) => String(Number(number) + start))),
    groups: [...groups.values()],
    amounts,
  }
}

/** "Day 4-10" ends with day 10; other labels are one period each. */
function lastOffset(label: string | undefined, index: number): number {
  const match = /(\d+)\s*-\s*(\d+)$/.exec(label ?? '')
  return match ? Number(match[2]) : Number(/(\d+)$/.exec(label ?? '')?.[1] ?? index)
}

/**
 * Average per period of what the cohorts show, as in PostHog: every cohort counts
 * the same, or by its size. Empty cohorts and periods still in progress would pull
 * it down, so they do not count.
 */
export function meanRetention(
  { cohorts, periods }: Pick<Retention, 'cohorts' | 'periods'>,
  mean: 'simple' | 'weighted' = 'simple',
): (number | null)[] {
  return periods.map((_, index) => {
    let sum = 0
    let weights = 0
    for (const { values, size, incompleteFrom } of cohorts) {
      const value = values[index] ?? null
      if (value === null || !size || index >= incompleteFrom) continue
      const weight = mean === 'weighted' ? size : 1
      sum += value * weight
      weights += weight
    }
    return weights ? sum / weights : null
  })
}
