import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchText } from '@/lib/search'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'actions',
  validateSearch: (search: Record<string, unknown>): { search?: string | undefined } => ({
    search: searchText(search.search),
  }),
  component: lazyRouteComponent(() => import('./actions-page'), 'ActionsPage'),
})

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'actions/new',
  component: lazyRouteComponent(() => import('./action-page'), 'NewActionPage'),
})

const detail = createRoute({
  getParentRoute: () => projectRoute,
  path: 'actions/$actionId',
  component: lazyRouteComponent(() => import('./action-page'), 'ActionPage'),
})

export const routes = [list, create, detail] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    actions: typeof routes
  }
}
