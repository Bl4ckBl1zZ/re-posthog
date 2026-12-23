import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchText } from '@/lib/search'

interface SqlSearch {
  /** A text to open in a tab. */
  q?: string | undefined
  /** Short id of an insight to open in a tab. */
  insight?: string | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'sql',
  validateSearch: (search: Record<string, unknown>): SqlSearch => ({
    // PostHog calls it `open_query`.
    q: searchText(search.q) ?? searchText(search.open_query),
    insight: searchText(search.insight),
  }),
  component: lazyRouteComponent(() => import('./sql-page'), 'SqlPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    sql: typeof routes
  }
}
