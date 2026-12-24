/** What the dates of a range are now, and calendars to pick them. All in the clock of the project. */
import { type DateRange, type DateUnit, DATE_UNITS, isAbsoluteDate } from '@/lib/date-range'
import { toLocalInput } from '@/lib/zoned'

const DAY = 86_400_000

/** The time that the clock of the project shows, written as if it was UTC, so that days can be counted. */
export const clockOf = (timezone: string, now = new Date()): Date => new Date(`${toLocalInput(now, timezone)}:00Z`)

const dayOf = (date: Date) => new Date(Date.UTC(date.getUTCFullYear(), date.getUTCMonth(), date.getUTCDate()))

function shift(date: Date, count: number, unit: DateUnit): Date {
  const next = new Date(date)
  const months = unit === 'm' ? count : unit === 'q' ? 3 * count : unit === 'y' ? 12 * count : 0
  if (months !== 0) {
    const day = next.getUTCDate()
    next.setUTCDate(1)
    next.setUTCMonth(next.getUTCMonth() + months)
    // A month before 31 March is the last day of February.
    next.setUTCDate(Math.min(day, new Date(Date.UTC(next.getUTCFullYear(), next.getUTCMonth() + 1, 0)).getUTCDate()))
    return next
  }
  const size: Partial<Record<DateUnit, number>> = { M: 60_000, h: 3_600_000, d: DAY, w: 7 * DAY }
  return new Date(next.getTime() + count * (size[unit] ?? 0))
}

function startOf(date: Date, unit: DateUnit, weekStart: number): Date {
  const day = dayOf(date)
  if (unit === 'w') return new Date(day.getTime() - ((day.getUTCDay() - weekStart + 7) % 7) * DAY)
  const [year, month] = [day.getUTCFullYear(), day.getUTCMonth()]
  if (unit === 'm') return new Date(Date.UTC(year, month, 1))
  if (unit === 'q') return new Date(Date.UTC(year, month - (month % 3), 1))
  return unit === 'y' ? new Date(Date.UTC(year, 0, 1)) : day
}

const FORM = /^-?(\d+)?([Mhdwmqy])(Start|End)?$/

function resolve(text: string, now: Date, weekStart: number): Date | null {
  if (isAbsoluteDate(text)) {
    const time = new Date(text.length === 10 ? `${text}T00:00:00Z` : `${text.slice(0, 19).replace(' ', 'T')}Z`)
    return Number.isNaN(time.getTime()) ? null : time
  }
  const [, count = '0', unit, edge] = FORM.exec(text) ?? []
  if (!unit) return null
  const at = shift(now, -Number(count), unit as DateUnit)
  if (!edge) return at
  const start = startOf(at, unit as DateUnit, weekStart)
  return edge === 'Start' ? start : new Date(shift(start, 1, unit as DateUnit).getTime() - 1000)
}

export interface Resolved {
  from: Date
  to: Date
  /** The time of the day matters. */
  hasTime: boolean
}

/** The first and the last moment of a range now, or `null` for one without a beginning. */
export function resolveRange({ date_from, date_to }: DateRange, now: Date, { weekStart = 1, isExact = false } = {}): Resolved | null {
  if (date_from === null || date_from === 'all') return null
  const from = resolve(date_from, now, weekStart)
  const to = date_to === null ? now : resolve(date_to, now, weekStart)
  if (!from || !to) return null
  const hasTime = isExact || /^-?\d+[Mh]$/.test(date_from) || date_from.length > 10
  return { from: hasTime ? from : dayOf(from), to, hasTime }
}

/** The same range, so much earlier: "-1w", or the time right before without it. */
export function resolveCompared(range: Resolved, compareTo: string | undefined): Resolved | null {
  if (compareTo !== undefined) {
    const [, count, unit] = /^-(\d+)([Mhdwmqy])$/.exec(compareTo) ?? []
    if (!count || !unit) return null
    const earlier = (date: Date) => shift(date, -Number(count), unit as DateUnit)
    return { ...range, from: earlier(range.from), to: earlier(range.to) }
  }
  const days = Math.max(1, Math.ceil((range.to.getTime() - range.from.getTime()) / DAY))
  const length = range.hasTime ? range.to.getTime() - range.from.getTime() : days * DAY
  return { ...range, from: new Date(range.from.getTime() - length), to: new Date(range.to.getTime() - length) }
}

const dayText = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' })
const timeText = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric', hour: '2-digit', minute: '2-digit', timeZone: 'UTC' })

export function describeResolved({ from, to, hasTime }: Resolved): string {
  const format = hasTime ? timeText : dayText
  const [first, last] = [format.format(from), format.format(to)]
  return first === last ? first : `${first} – ${last}`
}

/** `2026-12-24` */
export const toDay = (date: Date): string => date.toISOString().slice(0, 10)

/** The days of a month in weeks, with those of the months beside it. */
export function weeksOf(year: number, month: number, weekStart = 1): Date[][] {
  const first = startOf(new Date(Date.UTC(year, month, 1)), 'w', weekStart)
  const weeks = Array.from({ length: 6 }, (_, week) => Array.from({ length: 7 }, (_, day) => new Date(first.getTime() + (week * 7 + day) * DAY)))
  return weeks.filter((week) => week.some((day) => day.getUTCMonth() === month))
}

/** "-3w" as words. */
export function describeEarlier(compareTo: string): string {
  const [, count, unit] = /^-(\d+)([Mhdwmqy])$/.exec(compareTo) ?? []
  if (!count || !unit) return compareTo
  const name = DATE_UNITS[unit as DateUnit]
  return `${count} ${name}${count === '1' ? '' : 's'} earlier`
}

export const WEEK = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']

/** What of the range does not count, in words that stand above the chart. */
export function leftOut(dates: { daysOfWeek?: number[] | null | undefined; excludeIncompletePeriods?: boolean | null | undefined } | null | undefined): string[] {
  const kept = dates?.daysOfWeek
  const out = kept?.length ? [1, 2, 3, 4, 5, 6, 7].filter((day) => !kept.includes(day)) : []
  const key = out.join('')
  const names = key === '67' ? 'weekends' : key === '12345' ? 'weekdays' : out.map((day) => WEEK[day - 1]).join(', ')
  return [...(out.length > 0 ? [`Excluding ${names}`] : []), ...(dates?.excludeIncompletePeriods ? ['Incomplete periods excluded'] : [])]
}
