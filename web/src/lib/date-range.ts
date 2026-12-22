/**
 * Date ranges in PostHog's format, which saved insights and dashboards use:
 * `-7d`, `-24h`, `-1mStart`, `dStart`, `all`, or a date such as `2026-12-01`.
 * Units: h hour, d day, w week, m month, q quarter, y year, M minute.
 */
export interface DateRange {
  date_from: string | null
  /** `null` means now. */
  date_to: string | null
}

export interface DatePreset extends DateRange {
  label: string
}

const preset = (label: string, date_from: string, date_to: string | null = null): DatePreset => ({
  label,
  date_from,
  date_to,
})

export const DATE_PRESETS: readonly DatePreset[] = [
  preset('Today', 'dStart'),
  preset('Yesterday', '-1dStart', '-1dEnd'),
  preset('Last hour', '-1h'),
  preset('Last 24 hours', '-24h'),
  preset('Last 48 hours', '-48h'),
  preset('Last 7 days', '-7d'),
  preset('Last 14 days', '-14d'),
  preset('Last 30 days', '-30d'),
  preset('Last 90 days', '-90d'),
  preset('Last 180 days', '-180d'),
  preset('This week', 'wStart'),
  preset('Last week', '-1wStart', '-1wEnd'),
  preset('This month', 'mStart'),
  preset('Last month', '-1mStart', '-1mEnd'),
  preset('This year', 'yStart'),
  preset('All time', 'all'),
]

export const DATE_UNITS = {
  M: 'minute',
  h: 'hour',
  d: 'day',
  w: 'week',
  m: 'month',
  q: 'quarter',
  y: 'year',
} as const
export type DateUnit = keyof typeof DATE_UNITS

const RELATIVE = /^-?(\d+)?([Mhdwmqy])(Start|End)?$/
const ABSOLUTE = /^\d{4}-\d{2}-\d{2}/

/** `-30d` as its number and unit. `null` for every other form. */
export function parseRolling(value: string | null): { count: number; unit: DateUnit } | null {
  const match = value === null ? null : RELATIVE.exec(value)
  if (!match?.[1] || match[3]) return null
  return { count: Number(match[1]), unit: match[2] as DateUnit }
}

export const isAbsoluteDate = (value: string | null): value is string => value !== null && ABSOLUTE.test(value)

const day = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' })
/** The calendar date as written, whatever the time zone of the browser. */
const showDay = (value: string) => day.format(new Date(`${value.slice(0, 10)}T00:00:00Z`))

export function describeDateRange({ date_from, date_to }: DateRange): string {
  const known = DATE_PRESETS.find((item) => item.date_from === date_from && item.date_to === date_to)
  if (known) return known.label
  const rolling = parseRolling(date_from)
  if (rolling && date_to === null) {
    const unit = DATE_UNITS[rolling.unit]
    return `Last ${rolling.count} ${unit}${rolling.count === 1 ? '' : 's'}`
  }
  const from = isAbsoluteDate(date_from) ? showDay(date_from) : (date_from ?? 'the start')
  if (date_to === null) return `Since ${from}`
  const to = isAbsoluteDate(date_to) ? showDay(date_to) : date_to
  return from === to ? from : `${from} – ${to}`
}

/** Today's date in a time zone, as `2026-12-22`. */
export function todayIn(timeZone: string, now = new Date()): string {
  return new Intl.DateTimeFormat('en-CA', {
    timeZone,
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
  }).format(now)
}
