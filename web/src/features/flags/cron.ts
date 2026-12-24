import { fromLocalInput, toLocalInput } from '@/lib/zoned'

/** The five fields: minute, hour, day of the month, month, day of the week. */
type Fields = [Set<number>, Set<number>, Set<number>, Set<number>, Set<number>]

const RANGES = [
  [0, 59],
  [0, 23],
  [1, 31],
  [1, 12],
  [0, 7],
] as const
const NAMES: Record<number, readonly string[]> = {
  3: ['', 'JAN', 'FEB', 'MAR', 'APR', 'MAY', 'JUN', 'JUL', 'AUG', 'SEP', 'OCT', 'NOV', 'DEC'],
  4: ['SUN', 'MON', 'TUE', 'WED', 'THU', 'FRI', 'SAT'],
}
export const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday']
const MONTHS = ['', 'January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December']

function numberOf(text: string, field: number): number {
  const name = NAMES[field]?.indexOf(text.toUpperCase()) ?? -1
  if (name > -1 && text !== '') return name
  return /^\d+$/.test(text) ? Number(text) : NaN
}

function parseField(text: string, field: number): Set<number> | null {
  const [min, max] = RANGES[field] ?? [0, 0]
  const found = new Set<number>()
  for (const part of text.split(',')) {
    const [range = '', step] = part.split('/')
    const every = step === undefined ? 1 : /^\d+$/.test(step) ? Number(step) : 0
    if (every < 1) return null
    const [start = '', end] = range.split('-')
    const from = range === '*' ? min : numberOf(start, field)
    const to = range === '*' ? (field === 4 ? 6 : max) : end !== undefined ? numberOf(end, field) : step !== undefined ? max : from
    if (!(from >= min && to <= max && from <= to)) return null
    for (let value = from; value <= to; value += every) found.add(field === 4 ? value % 7 : value)
  }
  return found
}

/** Null for text that is no cron expression. */
export function parseCron(text: string): Fields | null {
  const parts = text.trim().split(/\s+/)
  if (parts.length !== 5) return null
  const fields = parts.map(parseField)
  return fields.every((field) => field !== null) ? (fields as Fields) : null
}

const MINUTE = 60_000
/** Longer than any gap that a useful expression has, but for the 29th of February. */
const MOST_DAYS = 4 * 366

/** The first run after `after`, in a time zone. Null if there is none. */
export function nextRun(cron: string, after: Date, timeZone: string): Date | null {
  const fields = parseCron(cron)
  if (!fields) return null
  const [minutes, hours, days, months, weekdays] = fields
  const [, , dayText = '', , weekdayText = ''] = cron.trim().split(/\s+/)
  const [firstMinute] = [...minutes].toSorted((a, b) => a - b)
  if (firstMinute === undefined) return null
  // Counts with the clock of the project, as if it were UTC.
  const start = Date.parse(`${toLocalInput(after, timeZone)}:00Z`)
  const day = new Date(start)
  day.setUTCHours(0, 0, 0, 0)
  for (let step = 0; step < MOST_DAYS; step += 1, day.setUTCDate(day.getUTCDate() + 1)) {
    const [isDay, isWeekday] = [days.has(day.getUTCDate()), weekdays.has(day.getUTCDay())]
    // With both given, one of them is enough.
    const fits = dayText.startsWith('*') || weekdayText.startsWith('*') ? isDay && isWeekday : isDay || isWeekday
    if (!months.has(day.getUTCMonth() + 1) || !fits) continue
    for (let minute = 0; minute < 1440; minute += 1) {
      if (!hours.has(Math.floor(minute / 60)) || !minutes.has(minute % 60)) continue
      const time = day.getTime() + minute * MINUTE
      if (time <= start) continue
      return fromLocalInput(new Date(time).toISOString().slice(0, 16), timeZone)
    }
  }
  return null
}

const two = (value: number) => String(value).padStart(2, '0')

function listed(values: Set<number>, names: readonly string[]): string {
  const sorted = [...values].toSorted((a, b) => a - b)
  const [first = 0, last = 0] = [sorted[0], sorted.at(-1)]
  if (sorted.length > 2 && last - first === sorted.length - 1) return `${names[first]} through ${names[last]}`
  return sorted.map((value) => names[value]).join(', ')
}

/** In words, as "At 09:00, Monday through Friday". Undefined for text that is no cron expression. */
export function describeCron(cron: string): string | undefined {
  const fields = parseCron(cron)
  if (!fields) return undefined
  const [minutes, hours, days, months, weekdays] = fields
  const [minuteText = '', hourText = ''] = cron.trim().split(/\s+/)
  const times = minutes.size * hours.size
  const step = /^\*\/(\d+)$/.exec(minuteText)?.[1]
  const everyHours = /^\*\/(\d+)$/.exec(hourText)?.[1]
  const parts = [
    times <= 4
      ? `At ${[...hours].flatMap((hour) => [...minutes].map((minute) => `${two(hour)}:${two(minute)}`)).join(', ')}`
      : minuteText === '*'
        ? 'Every minute'
        : step !== undefined
          ? `Every ${step} minutes`
          : `At ${[...minutes].join(', ')} minutes past the hour`,
  ]
  if (times > 4 && everyHours !== undefined) parts.push(`every ${everyHours} hours`)
  else if (times > 4 && hours.size < 24) parts.push(`between the hours ${[...hours].map(two).join(', ')}`)
  if (days.size < 31) parts.push(`on day ${[...days].join(', ')} of the month`)
  if (weekdays.size < 7) parts.push(days.size < 31 ? `or on ${listed(weekdays, DAYS)}` : listed(weekdays, DAYS))
  if (months.size < 12) parts.push(`only in ${listed(months, MONTHS)}`)
  return parts.join(', ')
}
