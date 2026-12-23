import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchOneOf, searchText } from '@/lib/search'

import type { Status } from './api'

type TabName = 'archived' | 'metrics' | 'holdouts'
interface ListSearch {
  tab?: TabName | undefined
  status?: Status | undefined
  search?: string | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    tab: searchOneOf(search.tab, ['archived', 'metrics', 'holdouts']),
    status: searchOneOf(search.status, ['draft', 'running', 'paused', 'stopped']),
    search: searchText(search.search),
  }),
  component: lazyRouteComponent(() => import('./list-page'), 'ExperimentsPage'),
})

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments/new',
  component: lazyRouteComponent(() => import('./new-page'), 'NewExperimentPage'),
})

const detail = createRoute({
  getParentRoute: () => projectRoute,
  path: 'experiments/$experimentId',
  component: lazyRouteComponent(() => import('./detail-page'), 'ExperimentPage'),
})

export const routes = [list, create, detail] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    experiments: typeof routes
  }
}
