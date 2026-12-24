/** Which intervals fit the dates and the series of an insight, as PostHog chooses them. */
import type { DateRange } from '@/lib/date-range'
import { isAbsoluteDate, parseRolling } from '@/lib/date-range'

import { displayOf, type InsightKind, type InsightQuery, isTotal, type QueryInterval, without } from './query'

const HOUR = 3_600_000
const DAY = 24 * HOUR
const UNITS: Record<string, number> = { M: 60_000, h: HOUR, d: DAY, w: 7 * DAY, m: 30 * DAY, q: 91 * DAY, y: 365 * DAY }

/** The ready ranges, by their first date. Those of the same length can differ: 90 days are days, 180 days months. */
const PRESETS: Record<string, QueryInterval> = {
  dStart: 'hour',
  '-1dStart': 'hour',
  '-1h': 'minute',
  '-24h': 'hour',
  '-48h': 'hour',
  '-7d': 'day',
  '-14d': 'day',
  '-30d': 'day',
  '-90d': 'day',
  '-180d': 'month',
  wStart: 'day',
  '-1wStart': 'day',
  mStart: 'day',
  '-1mStart': 'day',
  yStart: 'month',
  all: 'month',
}

const hasTime = (date: string | null) => date !== null && /T\d|\d{4}-\d{2}-\d{2} \d/.test(date)

/** The interval for a range. Only trends can count by the minute. */
export function intervalFor({ date_from, date_to }: DateRange, kind: InsightKind = 'TrendsQuery', now = Date.now()): QueryInterval {
  const byMinute: QueryInterval = kind === 'TrendsQuery' ? 'minute' : 'hour'
  const preset = date_from !== null && Object.hasOwn(PRESETS, date_from) ? PRESETS[date_from] : undefined
  if (preset && (date_to === null || date_to.endsWith('End'))) return preset === 'minute' ? byMinute : preset
  if (isAbsoluteDate(date_from)) {
    const to = isAbsoluteDate(date_to) ? Date.parse(date_to.length === 10 ? `${date_to}T23:59:59Z` : date_to) : now
    const length = to - Date.parse(date_from)
    if ((hasTime(date_from) || hasTime(date_to)) && length <= 12 * HOUR) return byMinute
    if (length <= 3 * DAY) return 'hour'
    return length <= 92 * DAY ? 'day' : 'month'
  }
  const rolling = parseRolling(date_from)
  if (!rolling) return 'day'
  const length = rolling.count * UNITS[rolling.unit]!
  if (length <= 12 * HOUR) return byMinute
  return length < 2 * DAY ? 'hour' : 'day'
}

/** Whether periods matter for what is shown. */
export const hasInterval = (query: InsightQuery): boolean =>
  query.kind === 'StickinessQuery' ||
  query.kind === 'LifecycleQuery' ||
  (query.kind === 'TrendsQuery' && !isTotal(displayOf(query))) ||
  (query.kind === 'FunnelsQuery' && query.funnelsFilter?.funnelVizType === 'trends')

/** Other dates. The interval follows them, unless somebody has chosen one. */
export function withDates(query: InsightQuery, range: InsightQuery['dateRange'], isPinned: boolean): InsightQuery {
  const next = without({ ...query, dateRange: without({ ...query.dateRange, ...range }) })
  // Only something else about them, such as the days of the week.
  if (isPinned || !hasInterval(query) || !range || !('date_from' in range)) return next
  return withInterval(next, intervalFor({ date_from: range.date_from ?? null, date_to: range.date_to ?? null }, query.kind))
}

/** Averages over several periods, by the interval. */
export const SMOOTHING: Partial<Record<QueryInterval, { value: string; label: string }[]>> = {
  minute: [{ value: '5', label: '5-minute average' }],
  hour: [{ value: '24', label: '24-hour average' }],
  day: [
    { value: '7', label: '7-day average' },
    { value: '28', label: '28-day average' },
  ],
}

/** An average over 7 days means nothing for hours. */
export function withInterval(query: InsightQuery, interval: QueryInterval): InsightQuery {
  const { smoothingIntervals: smoothing } = query.trendsFilter ?? {}
  const fits = smoothing === undefined || smoothing === 1 || SMOOTHING[interval]?.some(({ value }) => value === String(smoothing))
  return { ...query, interval: allowed(query, interval), ...(!fits && { trendsFilter: without({ ...query.trendsFilter, smoothingIntervals: undefined }) }) }
}

const counts = (query: InsightQuery, math: string) => (query.series ?? []).some((node) => node.math === math)

/** Why an interval cannot be chosen, if it cannot. */
export function whyNot(query: InsightQuery, interval: QueryInterval): string | undefined {
  if (interval === 'minute' && query.kind !== 'TrendsQuery') return 'Only trends can be counted by the minute.'
  if (query.kind !== 'TrendsQuery') return undefined
  if (counts(query, 'weekly_active') && (interval === 'hour' || interval === 'minute' || interval === 'month')) {
    return `Weekly active persons cannot be counted by the ${interval}.`
  }
  if (counts(query, 'monthly_active') && (interval === 'hour' || interval === 'minute')) return `Monthly active persons cannot be counted by the ${interval}.`
  return undefined
}

const allowed = (query: InsightQuery, interval: QueryInterval): QueryInterval => (whyNot(query, interval) ? 'day' : interval)

/** After other series: an interval that is not possible any more becomes days. */
export function withPossibleInterval(query: InsightQuery): InsightQuery {
  return query.interval && query.interval !== 'minute' && whyNot(query, query.interval) ? withInterval(query, 'day') : query
}
