import type { DashboardFilters } from './api'

const DAY = 86_400_000
const LENGTH: Record<string, number> = { minute: 60_000, hour: 3_600_000, day: DAY, week: 7 * DAY }

const parse = (text: string) => new Date(text.length === 10 ? `${text}T00:00:00Z` : `${text.slice(0, 19).replace(' ', 'T')}Z`)
const toDay = (date: Date) => date.toISOString().slice(0, 10)
const toTime = (date: Date) => date.toISOString().slice(0, 19).replace('T', ' ')

/** The start of the period after this one. Written times are those of the project, so no zone is applied. */
function after(date: Date, interval: string): Date {
  if (interval !== 'month') return new Date(date.getTime() + (LENGTH[interval] ?? DAY))
  const next = new Date(date)
  next.setUTCMonth(next.getUTCMonth() + 1)
  return next
}

/** The dates for the periods that somebody dragged over, by the starts of the first and the last one. `null` for no dates. */
export function zoomedDates(from: string, to: string, interval: string): Pick<DashboardFilters, 'date_from' | 'date_to' | 'explicitDate'> | null {
  const [first, last] = [parse(from), parse(to)].toSorted((a, b) => a.getTime() - b.getTime())
  if (!first || !last || Number.isNaN(first.getTime()) || Number.isNaN(last.getTime())) return null
  const end = after(last, interval)
  if (interval === 'hour' || interval === 'minute') {
    // Without this, the last hour would become the whole day.
    return { date_from: toTime(first), date_to: toTime(new Date(end.getTime() - 1000)), explicitDate: true }
  }
  return { date_from: toDay(first), date_to: toDay(new Date(end.getTime() - DAY)), explicitDate: null }
}
