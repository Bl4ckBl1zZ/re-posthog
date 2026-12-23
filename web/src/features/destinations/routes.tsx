import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchOneOf, searchText } from '@/lib/search'

import { DELIVERY_STATES } from './api'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'destinations',
  validateSearch: (search: Record<string, unknown>) => ({ tab: searchOneOf(search['tab'], ['events', 'exports']) }),
  component: lazyRouteComponent(() => import('./destinations-page'), 'DestinationsPage'),
})
const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'destinations/new',
  validateSearch: (search: Record<string, unknown>) => ({ template: searchText(search['template']) }),
  component: lazyRouteComponent(() => import('./destination-page'), 'NewDestinationPage'),
})
const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'destinations/$destinationId',
  validateSearch: (search: Record<string, unknown>) => ({
    tab: searchOneOf(search['tab'], ['settings', 'deliveries']),
    status: searchOneOf(search['status'], DELIVERY_STATES),
  }),
  component: lazyRouteComponent(() => import('./destination-page'), 'DestinationPage'),
})
const createExport = createRoute({
  getParentRoute: () => projectRoute,
  path: 'batch_exports/new',
  component: lazyRouteComponent(() => import('./export-page'), 'NewExportPage'),
})
const oneExport = createRoute({
  getParentRoute: () => projectRoute,
  path: 'batch_exports/$exportId',
  component: lazyRouteComponent(() => import('./export-page'), 'ExportPage'),
})

export const routes = [list, create, one, createExport, oneExport] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    destinations: typeof routes
  }
}
