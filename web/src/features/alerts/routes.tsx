import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchNumber, searchOneOf, searchText } from '@/lib/search'

export interface AlertsSearch {
  tab?: 'alerts' | 'subscriptions' | undefined
  /** What is open next to the list. */
  alert?: string | undefined
  subscription?: number | undefined
  /** Only those of one insight or dashboard. */
  insight?: number | undefined
  dashboard?: number | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'alerts',
  validateSearch: (search: Record<string, unknown>): AlertsSearch => ({
    tab: searchOneOf(search.tab, ['alerts', 'subscriptions']),
    alert: searchText(search.alert),
    subscription: searchNumber(search.subscription),
    insight: searchNumber(search.insight),
    dashboard: searchNumber(search.dashboard),
  }),
  component: lazyRouteComponent(() => import('./alerts-page'), 'AlertsPage'),
})

export const routes = [list] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    alerts: typeof routes
  }
}
