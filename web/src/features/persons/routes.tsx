import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'persons',
  component: lazyRouteComponent(() => import('./persons-page'), 'PersonsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    persons: typeof routes
  }
}
