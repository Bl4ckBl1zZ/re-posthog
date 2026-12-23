const number = new Intl.NumberFormat('en-US')
const compact = new Intl.NumberFormat('en-US', { notation: 'compact', maximumFractionDigits: 1 })
const short = new Intl.RelativeTimeFormat('en', { numeric: 'auto', style: 'narrow' })
/** `last mo.` reads badly. */
const long = new Intl.RelativeTimeFormat('en', { numeric: 'auto', style: 'long' })

export const formatNumber = (value: number) => number.format(value)
export const formatCompact = (value: number) => compact.format(value)

/** Dates come from other people's apps too. A wrong one must not take the page down. */
const isDate = (value: string | Date) => !Number.isNaN(new Date(value).getTime())
const UNKNOWN = 'unknown time'

/** `2026-12-22 14:03:05`, in the given time zone or that of the browser. */
export function formatDateTime(value: string | Date, timeZone?: string): string {
  if (!isDate(value)) return UNKNOWN
  return new Intl.DateTimeFormat('sv-SE', {
    dateStyle: 'short',
    timeStyle: 'medium',
    timeZone,
  }).format(new Date(value))
}

export function formatDate(value: string | Date, timeZone?: string): string {
  if (!isDate(value)) return UNKNOWN
  return new Intl.DateTimeFormat('en-GB', { dateStyle: 'medium', timeZone }).format(new Date(value))
}

const STEPS: [Intl.RelativeTimeFormatUnit, number][] = [
  ['year', 31_536_000],
  ['month', 2_592_000],
  ['day', 86_400],
  ['hour', 3600],
  ['minute', 60],
]

/** `5m ago`, `in 3d`. */
export function formatRelative(value: string | Date, now = Date.now()): string {
  if (!isDate(value)) return UNKNOWN
  const seconds = (new Date(value).getTime() - now) / 1000
  for (const [unit, size] of STEPS) {
    if (Math.abs(seconds) < size) continue
    const format = unit === 'month' || unit === 'year' ? long : short
    return format.format(Math.trunc(seconds / size), unit)
  }
  return 'just now'
}

export function plural(count: number, one: string, many = `${one}s`): string {
  return `${formatNumber(count)} ${count === 1 ? one : many}`
}
