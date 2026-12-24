import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import type { PropertyFilter } from '@/components/property-filter'
import { searchJson, searchText } from '@/lib/search'

import { type EventSearch, isFilters, readEventSearch } from './event-search'

interface LiveSearch {
  event?: string | undefined
  /** A distinct ID. */
  person?: string | undefined
  /** Properties of the event with one of some values. */
  filters?: PropertyFilter[] | undefined
}

const live = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/live',
  validateSearch: (search: Record<string, unknown>): LiveSearch => ({
    event: searchText(search.event),
    person: searchText(search.person),
    filters: searchJson(search.filters, isFilters),
  }),
  component: lazyRouteComponent(() => import('./live-page'), 'LivePage'),
})

interface ExploreSearch extends EventSearch {
  /** Time and id of the event whose details are open. */
  open?: string | undefined
}

const explore = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/explore',
  validateSearch: (search: Record<string, unknown>): ExploreSearch => ({ ...readEventSearch(search), open: searchText(search.open) }),
  component: lazyRouteComponent(() => import('./explore-page'), 'ExplorePage'),
})

const sessions = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/sessions',
  validateSearch: readEventSearch,
  component: lazyRouteComponent(() => import('./sessions-page'), 'SessionsPage'),
})

const session = createRoute({
  getParentRoute: () => projectRoute,
  path: 'activity/sessions/$sessionId',
  component: lazyRouteComponent(() => import('./session-page'), 'SessionPage'),
})

export const routes = [live, explore, sessions, session] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    events: typeof routes
  }
}
