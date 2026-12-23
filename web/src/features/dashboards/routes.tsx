import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'dashboard',
  component: lazyRouteComponent(() => import('./dashboards-page'), 'DashboardsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    dashboards: typeof routes
  }
}
