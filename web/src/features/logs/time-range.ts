import { DATE_UNITS, type DateRange, type DateUnit, parseRolling } from '@/lib/date-range'

/** Times of the pages for logs and traces: short ranges, exact ones, and zoom. */

export const DEFAULT_RANGE: DateRange = { date_from: '-1h', date_to: null }

export const QUICK: readonly { label: string; date_from: string }[] = [
  { label: '1 minute', date_from: '-1M' },
  { label: '5 minutes', date_from: '-5M' },
  { label: '15 minutes', date_from: '-15M' },
  { label: '30 minutes', date_from: '-30M' },
  { label: '1 hour', date_from: '-1h' },
  { label: '3 hours', date_from: '-3h' },
  { label: '6 hours', date_from: '-6h' },
  { label: '12 hours', date_from: '-12h' },
  { label: '24 hours', date_from: '-24h' },
  { label: '3 days', date_from: '-3d' },
  { label: '7 days', date_from: '-7d' },
]

const MINUTE = 60_000
const LENGTH: Record<DateUnit, number> = {
  M: MINUTE,
  h: 60 * MINUTE,
  d: 1440 * MINUTE,
  w: 7 * 1440 * MINUTE,
  m: 30 * 1440 * MINUTE,
  q: 91 * 1440 * MINUTE,
  y: 365 * 1440 * MINUTE,
}

/** `-90M` as milliseconds. */
export const lengthOf = (value: string | null): number | null => {
  const rolling = parseRolling(value)
  return rolling && rolling.count * LENGTH[rolling.unit]
}

/** Start and end in milliseconds. A range with other words, such as `dStart`, counts as its days. */
export function toWindow({ date_from, date_to }: DateRange, now = Date.now()): { from: number; to: number } {
  const read = (value: string | null): number | null => {
    if (value === null) return null
    const back = lengthOf(value)
    if (back !== null) return now - back
    const days = /^-(\d+)?dStart$/.exec(value)
    if (value === 'dStart' || days) {
      const start = new Date(now)
      start.setUTCHours(0, 0, 0, 0)
      return start.getTime() - Number(days?.[1] ?? 0) * LENGTH.d
    }
    const time = Date.parse(value)
    return Number.isNaN(time) ? null : time
  }
  const to = read(date_to) ?? now
  return { from: Math.min(read(date_from) ?? to - LENGTH.h, to), to }
}

export const isRolling = ({ date_from, date_to }: DateRange) => date_to === null && lengthOf(date_from) !== null

/** Twice as long (`factor` 2) or half. A rolling range stays one, an exact one grows around its middle. */
export function zoom(range: DateRange, factor: number, now = Date.now()): DateRange {
  const rolling = range.date_to === null ? parseRolling(range.date_from) : null
  if (rolling) {
    const count = rolling.count * factor
    if (count >= 1 && Number.isInteger(count)) return { date_from: `-${count}${rolling.unit}`, date_to: null }
    const minutes = Math.max(1, Math.round((rolling.count * factor * LENGTH[rolling.unit]) / MINUTE))
    return { date_from: `-${minutes}M`, date_to: null }
  }
  const { from, to } = toWindow(range, now)
  const middle = (from + to) / 2
  const half = Math.max(MINUTE, (to - from) * factor) / 2
  return between(middle - half, Math.min(middle + half, Math.max(now, to)))
}

export const between = (from: number, to: number): DateRange => ({
  date_from: new Date(from).toISOString(),
  date_to: new Date(to).toISOString(),
})

/** Some minutes before and after a time. */
export const around = (time: string, minutes: number): DateRange => {
  const middle = Date.parse(time)
  if (Number.isNaN(middle)) return DEFAULT_RANGE
  return between(middle - minutes * MINUTE, middle + minutes * MINUTE)
}

/** The time of the same length just before, or the same one a week ago. */
export function earlier(range: DateRange, by: 'previous' | 'week' | 'day', now = Date.now()): DateRange {
  const { from, to } = toWindow(range, now)
  const back = by === 'previous' ? to - from : by === 'week' ? LENGTH.w : LENGTH.d
  return between(from - back, to - back)
}

const pad = (value: number) => String(value).padStart(2, '0')

/**
 * What somebody typed as a start or end: `-30M`, `-2h`, `now`, or `2026-12-24 14:03`, which is in `timeZone`.
 * `undefined` if it is none of these, `null` for now.
 */
export function readTime(text: string, toUtc: (local: string) => Date): string | null | undefined {
  const typed = text.trim()
  if (typed === '' || /^now$/i.test(typed)) return null
  const rolling = /^-?(\d+)\s*(M|h|d|w|m|q|y|min|minutes?|hours?|days?|weeks?)$/.exec(typed)
  if (rolling) {
    const [, count = '1', unit = 'h'] = rolling
    const short = /^min/.test(unit) ? 'M' : unit.charAt(0)
    return Number(count) > 0 ? `-${Number(count)}${short}` : undefined
  }
  const exact = /^(\d{4})-(\d{1,2})-(\d{1,2})(?:[T ](\d{1,2}):(\d{2})(?::(\d{2}))?)?$/.exec(typed)
  if (!exact) {
    const isIso = /^\d{4}-\d{2}-\d{2}T.*(?:Z|[+-]\d{2}:?\d{2})$/.test(typed)
    return isIso && !Number.isNaN(Date.parse(typed)) ? new Date(typed).toISOString() : undefined
  }
  const [, year = '', month, day, hour, minute, second] = exact
  const local = `${year}-${pad(Number(month))}-${pad(Number(day))}T${pad(Number(hour ?? 0))}:${pad(Number(minute ?? 0))}`
  if (Number.isNaN(Date.parse(`${local}:00Z`))) return undefined
  return new Date(toUtc(local).getTime() + Number(second ?? 0) * 1000).toISOString()
}

/** `Last 15 minutes`, or `24 Dec 14:03 – 14:08`. */
export function describeRange({ date_from, date_to }: DateRange, timeZone: string): string {
  const rolling = parseRolling(date_from)
  if (rolling && date_to === null) {
    const unit = DATE_UNITS[rolling.unit]
    return `Last ${rolling.count === 1 ? '' : `${rolling.count} `}${unit}${rolling.count === 1 ? '' : 's'}`
  }
  const show = (value: string | null, other: string | null) => {
    if (value === null) return 'now'
    const time = new Date(value)
    // Words such as `dStart` and days without a time stay as they are.
    if (!value.includes('T') || Number.isNaN(time.getTime())) return value === 'dStart' ? 'start of today' : value
    const format = (options: Intl.DateTimeFormatOptions, moment: Date) =>
      new Intl.DateTimeFormat('en-GB', { ...options, timeZone }).format(moment)
    const day = (moment: Date) => format({ day: 'numeric', month: 'short' }, moment)
    const clock = format({ hour: '2-digit', minute: '2-digit', second: '2-digit' }, time).replace(/:00$/, '')
    const isSameDay = other !== null && other.includes('T') && day(new Date(other)) === day(time)
    return isSameDay ? clock : `${day(time)} ${clock}`
  }
  return `${show(date_from, null)} – ${show(date_to, date_from)}`
}
