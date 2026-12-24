import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import type { Frequency, SubscriptionInput } from './api'

export const WEEKDAYS = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday'] as const
export const capital = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

export type Recurrence = Pick<SubscriptionInput, 'frequency' | 'interval' | 'byweekday' | 'bysetpos' | 'start_date'>

/** Whether the days of the week can be chosen. */
export const hasDays = (frequency: Frequency, interval: number) => frequency === 'weekly' || (frequency === 'daily' && interval === 1)

const DAY = 86_400_000
/** Days of the calendar are counted in UTC, where all have 24 hours. */
const dayOf = (local: string) => Date.parse(`${local.slice(0, 10)}T00:00:00Z`)
const mondayBefore = (day: number) => day - ((new Date(day).getUTCDay() + 6) % 7) * DAY
const monthOf = (day: number) => new Date(day).getUTCFullYear() * 12 + new Date(day).getUTCMonth()
const weekdayOf = (day: number) => WEEKDAYS[(new Date(day).getUTCDay() + 6) % 7]!

/** Which of the fitting days of its month a day is, counted from the start or from the end. */
function isPosition(day: number, days: readonly string[], position: number): boolean {
  const month = monthOf(day)
  const fitting: number[] = []
  for (let other = day - (new Date(day).getUTCDate() - 1) * DAY; monthOf(other) === month; other += DAY) {
    if (days.includes(weekdayOf(other))) fitting.push(other)
  }
  return fitting.at(position > 0 ? position - 1 : position) === day
}

/** When the next one comes, by the rules of the server. `null` if there is none in the next years. */
export function nextDelivery({ frequency, interval, byweekday, bysetpos, start_date }: Recurrence, zone: string, now = new Date()): Date | null {
  const start = toLocalInput(start_date, zone)
  const first = dayOf(start)
  const days = byweekday && byweekday.length > 0 ? byweekday : null
  const fits = (day: number): boolean => {
    if (days && !days.includes(weekdayOf(day))) return false
    switch (frequency) {
      case 'daily':
        return ((day - first) / DAY) % interval === 0
      case 'weekly':
        if (!days && weekdayOf(day) !== weekdayOf(first)) return false
        return ((mondayBefore(day) - mondayBefore(first)) / (7 * DAY)) % interval === 0
      case 'monthly':
        if ((monthOf(day) - monthOf(first)) % interval !== 0) return false
        if (!days) return new Date(day).getUTCDate() === new Date(first).getUTCDate()
        return bysetpos ? isPosition(day, days, bysetpos) : true
      case 'yearly':
        return (
          (new Date(day).getUTCFullYear() - new Date(first).getUTCFullYear()) % interval === 0 &&
          (days !== null || new Date(day).toISOString().slice(5, 10) === new Date(first).toISOString().slice(5, 10))
        )
    }
  }
  const from = Math.max(first, dayOf(toLocalInput(now, zone)))
  for (let day = from; day < from + 5000 * DAY; day += DAY) {
    if (!fits(day)) continue
    const date = fromLocalInput(`${new Date(day).toISOString().slice(0, 10)}T${start.slice(11, 16)}`, zone)
    if (date > now) return date
  }
  return null
}

const POSITIONS: Record<number, string> = { 1: 'first', 2: 'second', 3: 'third', 4: 'fourth', [-1]: 'last' }

/** What the choice of days in a month is called. */
export function dayGroup(days: readonly string[]): string {
  if (days.length === 7) return 'day'
  return days.length === 5 && !days.includes('saturday') && !days.includes('sunday') ? 'weekday' : (days[0] ?? 'day')
}

/** Such as `Every 2 weeks on Monday and Friday at 09:00`. */
export function describeRecurrence({ frequency, interval, byweekday, bysetpos, start_date }: Recurrence, zone: string): string {
  const unit = { daily: 'day', weekly: 'week', monthly: 'month', yearly: 'year' }[frequency]
  const every = interval === 1 ? `Every ${unit}` : `Every ${interval} ${unit}s`
  const start = toLocalInput(start_date, zone)
  const days = byweekday ?? []
  let on = ''
  if (frequency === 'monthly') {
    on =
      days.length > 0 && bysetpos
        ? ` on the ${POSITIONS[bysetpos] ?? `${bysetpos}.`} ${WEEKDAYS.some((day) => day === dayGroup(days)) ? capital(dayGroup(days)) : dayGroup(days)}`
        : ` on day ${Number(start.slice(8, 10))}`
  } else if (days.length > 0 && days.length < 7) {
    const names = days.map(capital)
    on = ` on ${names.length === 1 ? names[0]! : `${names.slice(0, -1).join(', ')} and ${names.at(-1)!}`}`
  }
  return `${every}${on} at ${start.slice(11, 16)}`
}
