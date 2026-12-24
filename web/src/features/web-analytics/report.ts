import type { PropertyFilter } from '@/components/property-filter'

import { trends } from './api'
import { PAGES } from './breakdowns'
import type { WebSearch } from './search'

export interface PageAddress {
  /** Missing for a path alone. */
  host: string | null
  path: string
}

/**
 * Reads what someone picked or pasted: an address, one without `https://`, or a path. Not with `URL`, which would write
 * the `<id>` of a cleaned path in another way.
 */
export function readAddress(text: string): PageAddress {
  const [rest = ''] = text
    .trim()
    .replace(/^[a-z][a-z0-9+.-]*:\/\//i, '')
    .split(/[?#]/)
  if (rest.startsWith('/')) return { host: null, path: rest }
  const slash = rest.indexOf('/')
  return slash < 0 ? { host: rest.toLowerCase() || null, path: '/' } : { host: rest.slice(0, slash).toLowerCase(), path: rest.slice(slash) }
}

/** The page of a report as conditions of a search, in the place of the filters of the other tabs. */
export function reportSearch(search: WebSearch, url: string): WebSearch {
  const { host, path } = readAddress(url)
  const onHost: PropertyFilter[] = host && !search.domain ? [{ type: 'event', key: '$host', operator: 'exact', value: [host] }] : []
  return { ...search, goal: undefined, device: undefined, filters: [...onHost, ...PAGES[0]!.drill!(path, search.clean ?? true).filters] }
}

/** What people do on the page, besides looking at it. */
export function topEvents(search: WebSearch) {
  const others: PropertyFilter = { type: 'event_metadata', key: 'event', operator: 'is_not', value: ['$pageview', '$pageleave'] }
  return trends(
    'top events',
    [{ kind: 'EventsNode', event: null, name: 'All events', math: 'total' }],
    { ...search, compare: 'none', filters: [...(search.filters ?? []), others] },
    { breakdownFilter: { breakdown: 'event', breakdown_type: 'event_metadata', breakdown_limit: 10 }, trendsFilter: { display: 'ActionsBarValue' } },
  )
}
