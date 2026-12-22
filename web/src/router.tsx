import type { QueryClient } from '@tanstack/react-query'
import { createRouter, type RouterHistory } from '@tanstack/react-router'

import { LoadingState } from '@/components/states'

import { ErrorPage, NotFoundPage } from './app/root'
import {
  plainLinkRoute,
  projectRoute,
  projectStartRoute,
  rootRoute,
  signedInRoute,
  startRoute,
  unknownPageRoute,
} from './app/routes'
import { routes as annotations } from './features/annotations/routes'
import { publicRoutes, signedInRoutes } from './features/auth/routes'
import { routes as cohorts } from './features/cohorts/routes'
import { routes as dashboards } from './features/dashboards/routes'
import { routes as events } from './features/events/routes'
import { routes as flags } from './features/flags/routes'
import { routes as insights } from './features/insights/routes'
import { routes as persons } from './features/persons/routes'
import { routes as replay } from './features/replay/routes'
import { routes as settings } from './features/settings/routes'
import { routes as sql } from './features/sql/routes'
import { parseSearch, stringifySearch } from './lib/search'

/** The one place where routes of all features come together. Links are checked against it. */
const routeTree = rootRoute.addChildren([
  ...publicRoutes,
  signedInRoute.addChildren([
    startRoute,
    plainLinkRoute,
    ...signedInRoutes,
    projectRoute.addChildren([
      projectStartRoute,
      unknownPageRoute,
      ...annotations,
      ...cohorts,
      ...dashboards,
      ...events,
      ...flags,
      ...insights,
      ...persons,
      ...replay,
      ...settings,
      ...sql,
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
