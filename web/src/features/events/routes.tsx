import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchText } from '@/lib/search'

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

export const routes = [live] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    events: typeof routes
  }
}
