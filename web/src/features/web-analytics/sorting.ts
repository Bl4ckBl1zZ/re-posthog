import type { Sort } from '@/components/table'
import { formatDuration, formatShare } from '@/charts'
import { formatNumber } from '@/lib/format'

import type { WebSearch } from './search'
import type { WebState } from './use-search'

export interface Measure {
  label: string
  /** In `orderBy`. */
  order: string
  show: (value: number) => string
  moreIsBad?: boolean
}

export const MEASURES: Record<string, Measure> = {
  visitors: { label: 'Visitors', order: 'Visitors', show: formatNumber },
  views: { label: 'Views', order: 'Views', show: formatNumber },
  clicks: { label: 'Clicks', order: 'Clicks', show: formatNumber },
  avg_time_on_page: { label: 'Time on page', order: 'AvgTimeOnPage', show: (value) => formatDuration(value) },
  bounce_rate: { label: 'Bounce rate', order: 'BounceRate', show: (value) => formatShare(value), moreIsBad: true },
  converting_users: { label: 'Converting visitors', order: 'ConvertingUsers', show: formatNumber },
  total_conversions: { label: 'Conversions', order: 'TotalConversions', show: formatNumber },
  unique_conversions: { label: 'Converted', order: 'UniqueConversions', show: formatNumber },
  conversion_rate: { label: 'Rate', order: 'ConversionRate', show: (value) => formatShare(value) },
  rage_clicks: { label: 'Rage clicks', order: 'RageClicks', show: formatNumber, moreIsBad: true },
  dead_clicks: { label: 'Dead clicks', order: 'DeadClicks', show: formatNumber, moreIsBad: true },
  errors: { label: 'Errors', order: 'Errors', show: formatNumber, moreIsBad: true },
}

/** The one order of all tables, from the address. */
export function sortOf({ sort }: WebSearch): Sort | undefined {
  if (!sort) return undefined
  const column = sort.replace(/^-/, '')
  return Object.hasOwn(MEASURES, column) ? { column, descending: sort.startsWith('-') } : undefined
}

export const orderBy = (sort: Sort | undefined) => {
  const order = sort && MEASURES[sort.column]?.order
  return order && { orderBy: [order, sort.descending ? 'DESC' : 'ASC'] }
}

/** The largest first, which is what people look for, and the other way round with the next click. Without one, each table has its own. */
export const changeSort = (sort: Sort | undefined, change: WebState['change']) => (next: Sort | undefined) => {
  if (!next) return change({ sort: undefined })
  const descending = next.column === sort?.column ? next.descending : true
  change({ sort: `${descending ? '-' : ''}${next.column}` })
}
