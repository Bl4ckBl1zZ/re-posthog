import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import type { PropertyFilter } from '@/components/property-filter'
import { searchFlag, searchJson, searchNumber, searchText } from '@/lib/search'

interface LiveSearch {
  event?: string | undefined
  person?: string | undefined
}

const live = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/live',
  validateSearch: (search: Record<string, unknown>): LiveSearch => ({
    event: searchText(search.event),
    person: searchText(search.person),
  }),
  component: lazyRouteComponent(() => import('./live-page'), 'LivePage'),
})

interface ExploreSearch {
  event?: string | undefined
  /** Id of an action, instead of an event. */
  action?: number | undefined
  /** Shown until the list of actions is there. */
  action_name?: string | undefined
  filters?: PropertyFilter[] | undefined
  date_from?: string | undefined
  date_to?: string | undefined
  without_tests?: boolean | undefined
  /** The column that the events are sorted by. The time without it. */
  sort?: string | undefined
  ascending?: boolean | undefined
  /** HogQL with a title: see `explore.ts`. */
  columns?: string[] | undefined
  /** Time and id of the event whose details are open. */
  open?: string | undefined
}

const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) &&
  value.length > 0 &&
  value.every((item: unknown) => typeof item === 'object' && item !== null && 'key' in item && typeof item.key === 'string' && 'type' in item && typeof item.type === 'string')
const isColumns = (value: unknown): value is string[] =>
  Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'string')

const explore = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/explore',
  validateSearch: (search: Record<string, unknown>): ExploreSearch => ({
    event: searchText(search.event),
    action: searchNumber(search.action),
    action_name: searchText(search.action_name),
    filters: searchJson(search.filters, isFilters),
    date_from: searchText(search.date_from),
    date_to: searchText(search.date_to),
    without_tests: searchFlag(search.without_tests),
    sort: searchText(search.sort),
    ascending: searchFlag(search.ascending),
    columns: searchJson(search.columns, isColumns),
    open: searchText(search.open),
  }),
  component: lazyRouteComponent(() => import('./explore-page'), 'ExplorePage'),
})

export const routes = [live, explore] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    events: typeof routes
  }
}
