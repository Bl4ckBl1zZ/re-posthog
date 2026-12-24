import type { QueryClient } from '@tanstack/react-query'
import { type AnyRoute, createRouter, type RouterHistory } from '@tanstack/react-router'

import { LoadingState } from '@/components/states'

import { ErrorPage, NotFoundPage } from './app/root'
import {
  type FeatureRoutes,
  plainLinkRoute,
  projectRoute,
  projectStartRoute,
  rootRoute,
  signedInRoute,
  startRoute,
  unknownPageRoute,
} from './app/routes'
import { publicRoutes, signedInRoutes } from './features/auth/routes'
import { publicRoutes as sharedRoutes } from './features/dashboards/routes'
import { signedInRoutes as oauthRoutes } from './features/oauth/routes'
import { parseSearch, stringifySearch } from './lib/search'

/** The `routes` of every feature folder. Those of `auth` are outside of projects. */
const found = import.meta.glob<{ routes?: AnyRoute[] }>('./features/*/routes.tsx', { eager: true })
const featureRoutes = Object.values(found).flatMap(({ routes = [] }) => routes) as FeatureRoutes[keyof FeatureRoutes][number][]

/** The one place where routes of all features come together. Links are checked against it. */
const routeTree = rootRoute.addChildren([
  ...publicRoutes,
  ...sharedRoutes,
  signedInRoute.addChildren([
    startRoute,
    plainLinkRoute,
    ...signedInRoutes,
    ...oauthRoutes,
    projectRoute.addChildren([
      projectStartRoute,
      unknownPageRoute,
      ...featureRoutes,
    ]),
  ]),
])

export function createAppRouter(queryClient: QueryClient, history?: RouterHistory) {
  return createRouter({
    routeTree,
    context: { queryClient },
    ...(history && { history }),
    defaultPreload: 'intent',
    // Data belongs to the query cache, which knows better when it is old.
    defaultPreloadStaleTime: 0,
    defaultPendingComponent: LoadingState,
    defaultErrorComponent: ErrorPage,
    defaultNotFoundComponent: NotFoundPage,
    scrollRestoration: true,
    parseSearch,
    stringifySearch,
  })
}

declare module '@tanstack/react-router' {
  interface Register {
    router: ReturnType<typeof createAppRouter>
  }
}
