import type { QueryNode } from '@/api/query'
import type { PropertyFilter } from '@/components/property-filter'
import { completeGroups, isGroup, toGroups } from '@/components/property-filter/groups'
import { breakdownsOf } from '@/components/series/breakdown'
import { isEditableSeries } from '@/components/series/series'
import { plainText } from '@/lib/plain-text'

import { type InsightQuery, isInsightQuery } from './query'

const MARKS = /^\$\$_posthog_breakdown_/

export interface EventsSearch {
  event?: string | undefined
  action?: number | undefined
  action_name?: string | undefined
  filters?: PropertyFilter[] | undefined
  date_from?: string | undefined
  date_to?: string | undefined
  without_tests?: boolean | undefined
}

const pad = (value: number) => String(value).padStart(2, '0')

/** The last moment of a period that starts at `day`, as the list of events takes it. */
export function endOfPeriod(day: string, interval: string): string {
  const start = new Date(`${day.slice(0, 19).replace(' ', 'T')}${day.length === 10 ? 'T00:00:00' : ''}Z`)
  const end = new Date(start)
  if (interval === 'minute') end.setUTCMinutes(end.getUTCMinutes() + 1)
  else if (interval === 'hour') end.setUTCHours(end.getUTCHours() + 1)
  else if (interval === 'week') end.setUTCDate(end.getUTCDate() + 7)
  else if (interval === 'month') end.setUTCMonth(end.getUTCMonth() + 1)
  else end.setUTCDate(end.getUTCDate() + 1)
  end.setTime(end.getTime() - 1000)
  const date = `${end.getUTCFullYear()}-${pad(end.getUTCMonth() + 1)}-${pad(end.getUTCDate())}`
  const isShort = interval === 'minute' || interval === 'hour'
  return isShort ? `${date}T${pad(end.getUTCHours())}:${pad(end.getUTCMinutes())}:${pad(end.getUTCSeconds())}` : date
}

/**
 * The events behind a point of trends, as the search of the page with all events. `null` where that page cannot ask for
 * the same: other kinds of insight, conditions with "or", and the rest of a breakdown.
 */
export function eventsBehind(source: QueryNode): EventsSearch | null {
  const query = source.source as InsightQuery | undefined
  if (!query || !isInsightQuery(query) || query.kind !== 'TrendsQuery' || source.compare === 'previous') return null
  const node = query.series?.[Number(source.series ?? 0)]
  if (!node || !isEditableSeries(node)) return null
  const groups = completeGroups(toGroups(query.properties))
  const inner = groups?.values ?? []
  if (groups?.type === 'OR' && inner.length > 1) return null
  const filters: PropertyFilter[] = []
  for (const { type, values } of inner) {
    if (type === 'OR' && values.length > 1) return null
    for (const value of values) {
      if (isGroup(value)) return null
      filters.push(value)
    }
  }
  filters.push(...(node.properties ?? []))
  const values = source.breakdown === undefined ? [] : [source.breakdown].flat()
  const parts = breakdownsOf(query.breakdownFilter ?? {})
  for (const [index, value] of values.entries()) {
    const part = parts[index]
    const type = part?.type ?? 'event'
    if (!part || (type !== 'event' && type !== 'person') || (typeof value === 'string' && MARKS.test(value) && !value.includes('_null_'))) return null
    const isNone = value === null || value === '' || (typeof value === 'string' && MARKS.test(value))
    filters.push({ type, key: String(part.property), operator: isNone ? 'is_not_set' : 'exact', ...(!isNone && { value: [plainText(value)] }) })
  }
  const { day } = source
  const interval = query.interval ?? 'day'
  const isShort = interval === 'minute' || interval === 'hour'
  const dates =
    typeof day === 'string'
      ? { date_from: isShort ? day.slice(0, 19).replace(' ', 'T') : day.slice(0, 10), date_to: endOfPeriod(isShort ? day : day.slice(0, 10), interval) }
      : { date_from: query.dateRange?.date_from ?? '-7d', date_to: query.dateRange?.date_to ?? undefined }
  return {
    ...(node.kind === 'ActionsNode' ? { action: node.id, action_name: node.name } : { event: node.event ?? undefined }),
    ...(filters.length > 0 && { filters }),
    ...dates,
    ...(query.filterTestAccounts === true && { without_tests: true }),
  }
}

/** The list of people as an insight of its own. */
export const peopleInsight = (source: QueryNode): QueryNode => ({
  kind: 'ActorsQuery',
  source,
  select: ['actor', 'event_count', 'last_seen'],
  orderBy: ['event_count DESC'],
})
