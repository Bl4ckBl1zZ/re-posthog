import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchNumber, searchOneOf, searchText } from '@/lib/search'

export const LIST_TABS = ['events', 'exports', 'notifications', 'history'] as const
export const TABS = ['settings', 'metrics', 'deliveries', 'history'] as const
export const EXPORT_TABS = ['settings', 'metrics', 'runs', 'backfills', 'history'] as const

export interface ListSearch {
  tab?: (typeof LIST_TABS)[number] | undefined
  search?: string | undefined
  /** Id of the user who made it. */
  by?: number | undefined
  /** Those that are off are shown unless this is false. */
  paused?: boolean | undefined
}

export interface NewSearch {
  template?: string | undefined
  /** Id of an action, and the name of an event, that are sent. For links from their pages. */
  action?: number | undefined
  event?: string | undefined
}

/** `interval` is that of the metrics. */
interface TimeSearch {
  from?: string | undefined
  to?: string | undefined
  interval?: 'hour' | 'day' | 'week' | undefined
  /** Several states with commas between them. */
  status?: string | undefined
}

export interface DestinationSearch extends TimeSearch {
  tab?: (typeof TABS)[number] | undefined
  search?: string | undefined
  person?: string | undefined
}

export interface ExportSearch extends TimeSearch {
  tab?: (typeof EXPORT_TABS)[number] | undefined
  latest?: boolean | undefined
  backfill?: number | undefined
}

const times = (search: Record<string, unknown>): TimeSearch => ({
  from: searchText(search['from']),
  to: searchText(search['to']),
  interval: searchOneOf(search['interval'], ['hour', 'day', 'week']),
  status: searchText(search['status']),
})

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'destinations',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    tab: searchOneOf(search['tab'], LIST_TABS),
    search: searchText(search['search']),
    by: searchNumber(search['by']),
    paused: searchFlag(search['paused']),
  }),
  component: lazyRouteComponent(() => import('./destinations-page'), 'DestinationsPage'),
})
const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'destinations/new',
  validateSearch: (search: Record<string, unknown>): NewSearch => ({
    template: searchText(search['template']),
    action: searchNumber(search['action']),
    event: searchText(search['event']),
  }),
  component: lazyRouteComponent(() => import('./new-destination-page'), 'NewDestinationPage'),
})
const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'destinations/$destinationId',
  // Old links have the kind before the id.
  beforeLoad: ({ params: { teamId, destinationId } }) => {
    const [, kind, id = ''] = /^(hog|batch-export)-(.+)$/.exec(destinationId) ?? []
    if (kind === 'hog') throw redirect({ to: '/project/$teamId/destinations/$destinationId', params: { teamId, destinationId: id }, replace: true })
    if (kind === 'batch-export') throw redirect({ to: '/project/$teamId/batch_exports/$exportId', params: { teamId, exportId: id }, replace: true })
  },
  validateSearch: (search: Record<string, unknown>): DestinationSearch => ({
    ...times(search),
    tab: searchOneOf(search['tab'], TABS),
    search: searchText(search['search']),
    person: searchText(search['person']),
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
  validateSearch: (search: Record<string, unknown>): ExportSearch => ({
    ...times(search),
    tab: searchOneOf(search['tab'], EXPORT_TABS),
    latest: searchFlag(search['latest']),
    backfill: searchNumber(search['backfill']),
  }),
  component: lazyRouteComponent(() => import('./export-page'), 'ExportPage'),
})

export const routes = [list, create, one, createExport, oneExport] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    destinations: typeof routes
  }
}
