import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'insights',
  component: lazyRouteComponent(() => import('./insights-page'), 'InsightsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    insights: typeof routes
  }
}
