import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { signedInRoute } from '@/app/routes'

import { readRequest } from './api'

/** Apps send people here. Who is not signed in does that first and then comes back. */
const authorize = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/oauth/authorize',
  validateSearch: (search: Record<string, unknown>) => readRequest(search),
  component: lazyRouteComponent(() => import('./consent-page'), 'ConsentPage'),
})

export const signedInRoutes = [authorize] as const
