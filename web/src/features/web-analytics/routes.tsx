import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

import { readSearch } from './search'

const layout = createRoute({
  getParentRoute: () => projectRoute,
  path: 'web',
  validateSearch: readSearch,
  component: lazyRouteComponent(() => import('./layout'), 'WebLayout'),
})

const overview = createRoute({
  getParentRoute: () => layout,
  path: '/',
  component: lazyRouteComponent(() => import('./overview-page'), 'OverviewPage'),
})

const live = createRoute({
  getParentRoute: () => layout,
  path: 'live',
  component: lazyRouteComponent(() => import('./live-page'), 'WebLivePage'),
})

const vitals = createRoute({
  getParentRoute: () => layout,
  path: 'web-vitals',
  component: lazyRouteComponent(() => import('./vitals-page'), 'VitalsPage'),
})

const sessions = createRoute({
  getParentRoute: () => layout,
  path: 'sessions',
  component: lazyRouteComponent(() => import('./sessions-page'), 'SessionsPage'),
})

const attribution = createRoute({
  getParentRoute: () => layout,
  path: 'session-attribution-explorer',
  component: lazyRouteComponent(() => import('./attribution-page'), 'AttributionPage'),
})

export const routes = [layout.addChildren([overview, live, sessions, vitals, attribution])] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    webAnalytics: typeof routes
  }
}
