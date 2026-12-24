import { useQuery } from '@tanstack/react-query'

import type { QueryAnswer, QueryNode } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { isComplete, type PropertyFilter } from '@/components/property-filter'
import type { DateRange } from '@/lib/date-range'
import { isAbsoluteDate, parseRolling } from '@/lib/date-range'

import type { Breakdown } from './breakdowns'
import { type ChartInterval, type Goal, rangeOf, type WebSearch } from './search'

/** Now and in the period before. */
export type Pair = [now: number | null, before: number | null]

export interface OverviewItem {
  key: string
  kind: 'unit' | 'duration_s' | 'percentage'
  isIncreaseBad: boolean | null
  value: number | null
  previous: number | null
  changeFromPreviousPct: number | null
}

const isEvent = (key: string, value: string[]): PropertyFilter => ({ type: 'event', key, operator: 'exact', value })

/** All conditions of a page, also those of the site and the kind of device. */
export function conditionsOf({ filters = [], domain, device }: WebSearch): PropertyFilter[] {
  return [
    ...filters.filter(isComplete),
    ...(domain ? [isEvent('$host', [domain])] : []),
    ...(device ? [isEvent('$device_type', device === 'Desktop' ? ['Desktop'] : ['Mobile', 'Tablet'])] : []),
  ]
}

/** What all queries of a page have in common. */
export function common(search: WebSearch): Omit<QueryNode, 'kind'> {
  const { compare = 'previous', goal, clean = true, external = false } = search
  return {
    dateRange: rangeOf(search),
    properties: conditionsOf(search),
    filterTestAccounts: external,
    doPathCleaning: clean,
    ...(compare !== 'none' && rangeOf(search).date_from !== 'all' && {
      compareFilter: { compare: true, ...(compare === 'year' && { compare_to: '-1y' }) },
    }),
    ...(goal && { conversionGoal: 'actionId' in goal ? { actionId: goal.actionId } : goal }),
  }
}

export const isCompared = (search: WebSearch) => 'compareFilter' in common(search)

/** HogQL with the filters of the page at `{filters}`. `name` is only to tell the queries apart. */
export function hogql(name: string, query: string, search: WebSearch, range = rangeOf(search)): QueryNode {
  const { properties, filterTestAccounts } = common(search)
  const filters = { dateRange: range, properties, filterTestAccounts }
  return { kind: 'HogQLQuery', query, filters, tags: { productKey: 'web_analytics', name } }
}

/** About how many days a range has. */
function daysIn({ date_from, date_to }: DateRange, now: Date): number {
  const day = 86_400_000
  // Such as the `m` of `-1mStart`.
  const unit = /([dwmqy])(Start|End)?$/.exec(date_from ?? '')?.[1]
  if (isAbsoluteDate(date_from)) {
    const end = isAbsoluteDate(date_to) ? Date.parse(date_to) : now.getTime()
    return (end - Date.parse(date_from)) / day + 1
  }
  const rolling = parseRolling(date_from)
  const lengths = { M: 1 / 1440, h: 1 / 24, d: 1, w: 7, m: 30, q: 91, y: 365 }
  if (rolling) return rolling.count * lengths[rolling.unit]
  if (!unit) return 1000
  return lengths[unit as keyof typeof lengths]
}

/** The one that fits the dates, if nobody has chosen another. */
export function intervalOf(range: DateRange, now = new Date()): ChartInterval {
  const days = daysIn(range, now)
  return days <= 2 ? 'hour' : days <= 100 ? 'day' : days <= 400 ? 'week' : 'month'
}

/** The chosen one, unless the dates were made much longer since. */
export function chartInterval(search: WebSearch): ChartInterval {
  const range = rangeOf(search)
  return search.interval && fitsInterval(search.interval, range) ? search.interval : intervalOf(range)
}

/** The server refuses more points than anyone can read. */
export const fitsInterval = (interval: ChartInterval, range: DateRange, now = new Date()) => interval !== 'hour' || daysIn(range, now) <= 31

/** Lines over time, one for each series, with the filters of the page. */
export function trends(name: string, series: Record<string, unknown>[], search: WebSearch, more: Record<string, unknown> = {}): QueryNode {
  const { dateRange, properties, filterTestAccounts, compareFilter } = common(search)
  const tags = { productKey: 'web_analytics', name }
  const interval = chartInterval(search)
  return { kind: 'TrendsQuery', series, interval, dateRange, properties, filterTestAccounts, compareFilter, tags, ...more }
}

/** Views of pages and screens: apps send screens, and sites send pages. */
export const views = (math: string, custom_name: string) => {
  const nodes = ['$pageview', '$screen'].map((event) => ({ kind: 'EventsNode', event, name: event }))
  return { kind: 'GroupNode', operator: 'OR', nodes, custom_name, math }
}

/** People who reached the goal, or how often. */
export const goalSeries = (goal: Goal, math: string, custom_name: string) =>
  'actionId' in goal
    ? { kind: 'ActionsNode', id: goal.actionId, name: goal.name, custom_name, math }
    : { kind: 'EventsNode', event: goal.customEventName, name: goal.customEventName, custom_name, math }

/** Visitors over time, one line for each of the most common values. */
export function graphOf({ id, property, title }: Breakdown, search: WebSearch): QueryNode {
  const breakdownFilter = property && {
    breakdown: property.key,
    breakdown_type: property.type,
    breakdown_path_cleaning: search.clean ?? true,
  }
  return trends(`graph ${id}`, [views('dau', title)], { ...search, compare: 'none' }, { breakdownFilter })
}

/** Runs HogQL again and again, past what the server keeps. Not in a tab that nobody sees. */
export function useLiveQuery<Row extends unknown[]>(teamId: number, name: string, query: string, seconds: number) {
  return useQuery({
    queryKey: ['web-live', teamId, name, query],
    queryFn: async ({ signal }) => {
      const node = { kind: 'HogQLQuery', query, tags: { productKey: 'web_analytics', name } }
      const body = { query: node, refresh: 'force_blocking' }
      const answer = await request<QueryAnswer<Row[]>>('POST', environmentPath(teamId, 'query/'), { body, signal })
      return answer.results
    },
    refetchInterval: seconds * 1000,
    retry: false,
  })
}

/** Someone is there if they sent something in the last five minutes. */
export function useOnline(teamId: number): number | undefined {
  const query = 'SELECT uniq(person_id) FROM events WHERE timestamp > now() - INTERVAL 5 MINUTE AND timestamp <= now()'
  return useLiveQuery<[number]>(teamId, 'online', query, 30).data?.[0]?.[0]
}
