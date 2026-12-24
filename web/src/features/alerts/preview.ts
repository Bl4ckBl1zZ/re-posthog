import type { QueryAnswer } from '@/api/query'
import type { FunnelStep, TrendResult } from '@/charts'
import { plainText } from '@/lib/plain-text'

import type { InsightFacts } from './insight-facts'
import { type AlertValues, boundsOf, canCheckOngoing, isRelative } from './values'

interface PreviewLine {
  label: string
  days: string[]
  values: (number | null)[]
}

/** What an alert would see in the insight as it is now. */
export interface Preview {
  /** Over time, up to the period that would be judged. */
  lines: PreviewLine[]
  /** The values that would be judged, one for each line, row or value of a breakdown. */
  judged: { label: string; value: number }[]
  /** Those of them that are outside of the limits. */
  breaching: { label: string; value: number }[]
  /** In how many of the periods it would have fired, if they were judged one after the other. */
  fired: number
  periods: number
  isPercent: boolean
  hasLimits: boolean
}

const numberOf = (value: unknown): number | null => {
  if (typeof value === 'number') return Number.isFinite(value) ? value : null
  // Large numbers and decimals of ClickHouse.
  if (typeof value === 'string' && value.trim() !== '' && Number.isFinite(Number(value))) return Number(value)
  return null
}

/** The changes from one value to the next, as the server judges them. */
export function changes(values: readonly (number | null)[], condition: AlertValues['condition'], percent: boolean): (number | null)[] {
  if (condition === 'absolute_value') return [...values]
  return values.map((now, index) => {
    const before = values[index - 1]
    if (now === null || before === null || before === undefined) return null
    const change = condition === 'relative_increase' ? now - before : before - now
    if (!percent) return change
    if (before === 0) return now === 0 ? 0 : null
    return (change / before) * 100
  })
}

/** Columns with numbers of an SQL result, and the others. */
export function columnsOf({ columns, results }: Pick<QueryAnswer, 'columns' | 'results'>): { all: string[]; numbers: string[] } {
  const all = columns ?? []
  const rows = Array.isArray(results) ? (results as unknown[][]) : []
  const isNumber = (index: number) => rows.some((row) => numberOf(row[index]) !== null) && rows.every((row) => row[index] === null || numberOf(row[index]) !== null)
  return { all, numbers: rows.length === 0 ? all : all.filter((_, index) => isNumber(index)) }
}

/** Up to so many values of a breakdown are drawn. */
const MAX_LINES = 25

function trendLines(results: TrendResult[], values: AlertValues, facts: InsightFacts): PreviewLine[] {
  const now = results.filter(({ compare_label }) => compare_label !== 'previous')
  const isFunnel = facts.kind === 'FunnelsQuery'
  const chosen = facts.hasBreakdown || isFunnel ? now.slice(0, MAX_LINES) : now.slice(Number(values.series) || 0).slice(0, 1)
  return chosen.map(({ label, custom_name, data, days, aggregated_value }) => ({
    label: custom_name || label || 'Conversion',
    days: facts.isOverTime ? days : [''],
    values: facts.isOverTime ? data : [aggregated_value ?? null],
  }))
}

function funnelLines(results: unknown, step: string): PreviewLine[] {
  const list = Array.isArray(results) ? (results as FunnelStep[] | FunnelStep[][]) : []
  const funnels = (Array.isArray(list[0]) ? list : [list]) as FunnelStep[][]
  return funnels.flatMap((steps) => {
    const [kind, at] = step.split(':')
    const index = at === undefined ? steps.length - 1 : Number(at)
    const found = steps[index]
    const base = steps[kind === 'prev' ? index - 1 : 0]
    if (!found || !base) return []
    const breakdown = found.breakdown_value
    const label = breakdown === undefined || breakdown === null ? found.custom_name || found.name : String(breakdown)
    return [{ label, days: [''], values: [base.count === 0 ? 0 : (found.count / base.count) * 100] }]
  })
}

function tableLines(answer: QueryAnswer, values: AlertValues): PreviewLine[] {
  const { all, numbers } = columnsOf(answer)
  const rows = Array.isArray(answer.results) ? (answer.results as unknown[][]) : []
  const column = all.indexOf(values.column || (numbers.length === 1 ? numbers[0]! : ''))
  if (column < 0) return []
  const label = values.labelColumn === '' ? -1 : all.indexOf(values.labelColumn)
  const nameOf = (row: unknown[] | undefined, index: number) => (label < 0 || !row ? `Row ${index + 1}` : plainText(row[label]))
  if (values.rows === 'any_row') return rows.map((row, index) => ({ label: nameOf(row, index), days: [''], values: [numberOf(row[column])] }))
  const ordered = values.rows === 'first_row' ? rows.toReversed() : rows
  return [
    {
      label: nameOf(ordered.at(-1), values.rows === 'first_row' ? 0 : rows.length - 1),
      days: ordered.map((row, index) => nameOf(row, index)),
      values: ordered.map((row) => numberOf(row[column])),
    },
  ]
}

export function previewOf(answer: QueryAnswer, values: AlertValues, facts: InsightFacts): Preview {
  const isTable = facts.kind === 'HogQLQuery'
  const raw = isTable
    ? tableLines(answer, values)
    : facts.kind === 'FunnelsQuery' && !facts.isOverTime
      ? funnelLines(answer.results, values.step)
      : trendLines(Array.isArray(answer.results) ? (answer.results as TrendResult[]) : [], values, facts)
  const isDetector = values.mode === 'detector'
  const relative = !isDetector && isRelative(values)
  const percent = relative && (values.percent || facts.kind === 'FunnelsQuery')
  const isOngoing = values.ongoing && canCheckOngoing(values, facts)
  const skipped = facts.isOverTime ? (isOngoing ? 0 : (Number(values.delay) || 0) + (facts.leavesOutCurrent ? 0 : 1)) : 0
  const lines = raw.map(({ label, days, values: all }) => {
    const end = Math.max(0, all.length - skipped)
    const changed = changes(all.slice(0, end), isDetector ? 'absolute_value' : values.condition, percent)
    // The first one has nothing to be compared with.
    const start = relative ? 1 : 0
    return { label, days: days.slice(start, end), values: changed.slice(start) }
  })
  const { lower, upper } = isDetector ? { lower: null, upper: null } : boundsOf(values)
  const isOutside = (value: number | null | undefined): value is number =>
    typeof value === 'number' && ((lower !== null && value < lower) || (upper !== null && value > upper))
  const judged = lines.flatMap(({ label, values: all }) => {
    const value = all.at(-1)
    return typeof value === 'number' ? [{ label, value }] : []
  })
  const periods = Math.max(0, ...lines.map((line) => line.values.length))
  const fired = Array.from({ length: periods }, (_, index) => lines.some((line) => isOutside(line.values[index]))).filter(Boolean).length
  return {
    lines,
    judged,
    breaching: judged.filter(({ value }) => isOutside(value)),
    fired,
    periods,
    isPercent: percent || facts.kind === 'FunnelsQuery',
    hasLimits: lower !== null || upper !== null,
  }
}
