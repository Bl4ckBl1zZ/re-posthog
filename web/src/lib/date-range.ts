/**
 * Date ranges in PostHog's format, which saved insights and dashboards use:
 * `-7d`, `-24h`, `-1mStart`, `dStart`, `all`, or a date such as `2026-12-01`.
 * Units: h hour, d day, w week, m month, q quarter, y year, M minute.
 */
export interface DateRange {
  date_from: string | null
  /** `null` means now. */
  date_to: string | null
  /** Counts from the very time, and does not begin and end with whole days. Only where a query knows it. */
  explicitDate?: boolean
}

export interface DatePreset extends DateRange {
  label: string
  /** Only in the list while it is the one in use. */
  isRare?: true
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
  { ...preset('Last 48 hours', '-48h'), isRare: true },
  preset('Last 7 days', '-7d'),
  preset('Last 14 days', '-14d'),
  preset('Last 30 days', '-30d'),
  preset('Last 90 days', '-90d'),
  preset('Last 180 days', '-180d'),
  preset('Last week', '-1wStart', '-1wEnd'),
  preset('Last month', '-1mStart', '-1mEnd'),
  preset('This week', 'wStart'),
  preset('This month', 'mStart'),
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
export const showDay = (value: string) => day.format(new Date(`${value.slice(0, 10)}T00:00:00Z`))
/** `14:30` of `2026-12-01T14:30:00`. Nothing if it is a whole day. */
export const timeOf = (value: string | null) => /^\d{4}-\d{2}-\d{2}[T ](\d{2}:\d{2})/.exec(value ?? '')?.[1]
/** With the time, if there is one. */
const showMoment = (value: string) => {
  const time = timeOf(value)
  return time === undefined ? showDay(value) : `${showDay(value)}, ${time}`
}

export function describeDateRange({ date_from, date_to }: DateRange): string {
  const known = DATE_PRESETS.find((item) => item.date_from === date_from && item.date_to === date_to)
  if (known) return known.label
  const rolling = parseRolling(date_from)
  if (rolling && date_to === null) {
    const unit = DATE_UNITS[rolling.unit]
    return `Last ${rolling.count} ${unit}${rolling.count === 1 ? '' : 's'}`
  }
  if (!isAbsoluteDate(date_from) || !isAbsoluteDate(date_to)) {
    const from = isAbsoluteDate(date_from) ? showMoment(date_from) : (date_from ?? 'the start')
    if (date_to === null) return `Since ${from}`
    const to = isAbsoluteDate(date_to) ? showMoment(date_to) : date_to
    return from === to ? from : `${from} – ${to}`
  }
  const days = [showDay(date_from), showDay(date_to)] as const
  // From the start of a day to the end of one: the times say nothing new.
  const isWhole = (timeOf(date_from) ?? '00:00') === '00:00' && (timeOf(date_to) ?? '23:59') === '23:59'
  if (isWhole) return days[0] === days[1] ? days[0] : `${days[0]} – ${days[1]}`
  const [start, end] = [timeOf(date_from) ?? '00:00', timeOf(date_to) ?? '23:59']
  return days[0] === days[1] ? `${days[0]}, ${start} – ${end}` : `${days[0]}, ${start} – ${days[1]}, ${end}`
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

/** What the calendars of the open project go by. The frame sets it, so that not every page has to pass it on. */
const calendar: { timeZone: string | undefined; weekStart: 0 | 1 } = { timeZone: undefined, weekStart: 0 }
export function setProjectCalendar(next: { timeZone: string; /** 0 for Sunday, 1 for Monday. */ weekStart: 0 | 1 }) {
  Object.assign(calendar, next)
}
export const weekStartOfProject = () => calendar.weekStart
export const todayOfProject = () => todayIn(calendar.timeZone ?? Intl.DateTimeFormat().resolvedOptions().timeZone)

const DAY = 86_400_000
const toMs = (date: string) => Date.parse(`${date.slice(0, 10)}T00:00:00Z`)
const toText = (ms: number) => new Date(ms).toISOString().slice(0, 10)

/** Days are texts such as `2026-12-22`, so no time zone can move them. */
export const addDays = (date: string, days: number) => toText(toMs(date) + days * DAY)
/** The 31st becomes the last day of a shorter month. */
export function addMonths(date: string, months: number): string {
  const from = new Date(toMs(date))
  const first = Date.UTC(from.getUTCFullYear(), from.getUTCMonth() + months, 1)
  const last = new Date(Date.UTC(from.getUTCFullYear(), from.getUTCMonth() + months + 1, 0)).getUTCDate()
  return toText(first + (Math.min(from.getUTCDate(), last) - 1) * DAY)
}
export const startOfMonth = (date: string) => `${date.slice(0, 7)}-01`
/** How many days of the week come before it. */
export const dayOfWeek = (date: string, weekStart: 0 | 1) => (new Date(toMs(date)).getUTCDay() - weekStart + 7) % 7

/** The day that `-1mStart` or `-7d` stands for. `null` for hours, and for no limit. */
export function resolveDay(value: string | null, today = todayOfProject(), weekStart = weekStartOfProject()): string | null {
  if (isAbsoluteDate(value)) return value.slice(0, 10)
  const match = value === null ? null : RELATIVE.exec(value)
  if (!match) return null
  const count = Number(match[1] ?? 0)
  const unit = match[2] as DateUnit
  const edge = match[3]
  if (unit === 'M' || unit === 'h') return null
  if (unit === 'd') return addDays(today, -count)
  if (unit === 'w') {
    const day = addDays(today, -7 * count)
    if (!edge) return day
    const start = addDays(day, -dayOfWeek(day, weekStart))
    return edge === 'Start' ? start : addDays(start, 6)
  }
  const months = unit === 'm' ? 1 : unit === 'q' ? 3 : 12
  const day = addMonths(today, -count * months)
  if (!edge) return day
  const start = addMonths(startOfMonth(day), -((Number(day.slice(5, 7)) - 1) % months))
  return edge === 'Start' ? start : addDays(addMonths(start, months), -1)
}

/** The days of a range, as help for "Last month". Nothing where it says no more than the name. */
export function daysOfRange({ date_from, date_to }: DateRange, today = todayOfProject()): string | undefined {
  const from = resolveDay(date_from, today)
  if (from === null || isAbsoluteDate(date_from)) return undefined
  const to = resolveDay(date_to, today) ?? today
  return from === to ? showDay(from) : `${showDay(from)} – ${showDay(to)}`
}
