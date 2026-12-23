import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'cohorts',
  component: lazyRouteComponent(() => import('./cohorts-page'), 'CohortsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    cohorts: typeof routes
  }
}
