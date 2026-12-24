import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchOneOf, searchText } from '@/lib/search'

export interface InstanceSearch {
  /** Without it the overview. */
  tab?: 'overview' | 'metrics' | 'deletions' | undefined
  /** The jobs to show. */
  state?: 'ready' | 'running' | 'done' | 'failed' | undefined
  kind?: string | undefined
}

const status = createRoute({
  getParentRoute: () => projectRoute,
  path: 'instance',
  validateSearch: (search: Record<string, unknown>): InstanceSearch => ({
    tab: searchOneOf(search.tab, ['overview', 'metrics', 'deletions']),
    state: searchOneOf(search.state, ['ready', 'running', 'done', 'failed']),
    kind: searchText(search.kind),
  }),
  component: lazyRouteComponent(() => import('./instance-page'), 'InstancePage'),
})

export const routes = [status] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    instance: typeof routes
  }
}
