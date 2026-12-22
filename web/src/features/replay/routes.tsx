import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay',
  component: lazyRouteComponent(() => import('./replay-page'), 'ReplayPage'),
})

export const routes = [list] as const
