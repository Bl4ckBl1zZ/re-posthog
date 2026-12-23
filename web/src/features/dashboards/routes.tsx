import { createRoute, lazyRouteComponent, notFound } from '@tanstack/react-router'

import { projectRoute, rootRoute } from '@/app/routes'
import { searchFlag, searchJson, searchNumber, searchText } from '@/lib/search'

import type { DashboardFilters, VariableValues } from './api'

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

export interface DashboardSearch {
  /** Filters that only this address has. Without them, those that are saved. */
  filters?: DashboardFilters | undefined
  variables?: VariableValues | undefined
  /** Minutes between two calculations. */
  refresh?: number | undefined
  full?: boolean | undefined
  /** The choices of its quick filters, as PostHog writes them. */
  quick_filters?: string | undefined
}

const home = createRoute({
  getParentRoute: () => projectRoute,
  path: 'home',
  component: lazyRouteComponent(() => import('./home-page'), 'HomePage'),
})

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'dashboard',
  validateSearch: (search: Record<string, unknown>): { search?: string | undefined } => ({ search: searchText(search.search) }),
  component: lazyRouteComponent(() => import('./dashboards-page'), 'DashboardsPage'),
})

const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'dashboard/$dashboardId',
  params: {
    parse: ({ dashboardId }) => {
      if (!/^\d{1,15}$/.test(dashboardId)) throw notFound()
      return { dashboardId: Number(dashboardId) }
    },
    stringify: ({ dashboardId }) => ({ dashboardId: String(dashboardId) }),
  },
  validateSearch: (search: Record<string, unknown>): DashboardSearch => ({
    filters: searchJson(search.filters, isObject),
    variables: searchJson(search.variables, isObject) as VariableValues | undefined,
    refresh: searchNumber(search.refresh),
    full: searchFlag(search.full),
    quick_filters: searchText(search.quick_filters),
  }),
  component: lazyRouteComponent(() => import('./dashboard-page'), 'DashboardPage'),
})

export const routes = [home, list, one] as const

const sharedPage = lazyRouteComponent(() => import('./shared-page'), 'SharedPage')
const shared = createRoute({ getParentRoute: () => rootRoute, path: '/shared/$token', component: sharedPage })
/** An address of old versions of PostHog. */
const sharedDashboard = createRoute({
  getParentRoute: () => rootRoute,
  path: '/shared_dashboard/$token',
  component: sharedPage,
})
const embedded = createRoute({
  getParentRoute: () => rootRoute,
  path: '/embedded/$token',
  component: lazyRouteComponent(() => import('./shared-page'), 'EmbeddedPage'),
})

/** Pages without an account. */
export const publicRoutes = [shared, sharedDashboard, embedded] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    dashboards: typeof routes
  }
}
