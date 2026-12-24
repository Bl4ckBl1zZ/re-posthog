import { DEFAULT_LOCALE } from './format'
import { type Wall, wallMs } from './time'

const two = (value: number) => String(value).padStart(2, '0')

const ordinal = (day: number) => `${day}${day % 100 >= 11 && day % 100 <= 13 ? 'th' : (['th', 'st', 'nd', 'rd'][day % 10] ?? 'th')}`

/** The parts of a pattern as PostHog stores it, such as `MMM D, YYYY`. Text in square brackets stays as it is. */
const PARTS = /\[([^\]]*)\]|YYYY|YY|MMMM|MMM|MM|M|dddd|ddd|DD|Do|D|HH|H|hh|h|mm|m|ss|s|A|a/g

/** A time in the form of a pattern. */
export function writeDate(wall: Wall, pattern: string, locale = DEFAULT_LOCALE): string {
  const { year, month, day, hour, minute, second } = wall
  const word = (options: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(locale, { ...options, timeZone: 'UTC' }).format(wallMs(wall))
  const twelve = hour % 12 || 12
  const write: Record<string, () => string> = {
    YYYY: () => String(year),
    YY: () => two(year % 100),
    MMMM: () => word({ month: 'long' }),
    MMM: () => word({ month: 'short' }),
    MM: () => two(month),
    M: () => String(month),
    dddd: () => word({ weekday: 'long' }),
    ddd: () => word({ weekday: 'short' }),
    DD: () => two(day),
    Do: () => ordinal(day),
    D: () => String(day),
    HH: () => two(hour),
    H: () => String(hour),
    hh: () => two(twelve),
    h: () => String(twelve),
    mm: () => two(minute),
    m: () => String(minute),
    ss: () => two(second),
    s: () => String(second),
    A: () => (hour < 12 ? 'AM' : 'PM'),
    a: () => (hour < 12 ? 'am' : 'pm'),
  }
  return pattern.replace(PARTS, (part: string, kept: string | undefined) => kept ?? write[part]?.() ?? part)
}
