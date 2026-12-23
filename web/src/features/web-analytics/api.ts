import { useQuery } from '@tanstack/react-query'

import type { QueryAnswer, QueryNode } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { isComplete } from '@/components/property-filter'
import type { DateRange } from '@/lib/date-range'
import { isAbsoluteDate, parseRolling } from '@/lib/date-range'

import { rangeOf, type WebSearch } from './search'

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

/** What all queries of a page have in common. */
export function common(search: WebSearch): Omit<QueryNode, 'kind'> {
  const { compare = 'previous', goal, clean = true, external = false } = search
  return {
    dateRange: rangeOf(search),
    properties: (search.filters ?? []).filter(isComplete),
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

export type ChartInterval = 'hour' | 'day' | 'week' | 'month'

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

export function intervalOf(range: DateRange, now = new Date()): ChartInterval {
  const days = daysIn(range, now)
  return days <= 2 ? 'hour' : days <= 100 ? 'day' : days <= 400 ? 'week' : 'month'
}

/** Lines over time, one for each series, with the filters of the page. */
export function trends(name: string, series: Record<string, unknown>[], search: WebSearch): QueryNode {
  const { dateRange, properties, filterTestAccounts, compareFilter } = common(search)
  const tags = { productKey: 'web_analytics', name }
  const interval = intervalOf(rangeOf(search))
  return { kind: 'TrendsQuery', series, interval, dateRange, properties, filterTestAccounts, compareFilter, tags }
}

/** Runs HogQL again and again, past what the server keeps. */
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
