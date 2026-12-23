import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'annotations',
  component: lazyRouteComponent(() => import('./annotations-page'), 'AnnotationsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    annotations: typeof routes
  }
}
