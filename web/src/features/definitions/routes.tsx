import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchOneOf, searchText } from '@/lib/search'

export const EVENT_FILTERS = ['event_custom', 'event_posthog', 'verified'] as const
export type EventFilter = (typeof EVENT_FILTERS)[number]
/** Of a group type: its number. */
export const OWNERS = ['person', 'session', '0', '1', '2', '3', '4'] as const
export type Owner = (typeof OWNERS)[number]

const events = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/events',
  validateSearch: (search: Record<string, unknown>): { q?: string | undefined; only?: EventFilter | undefined } => ({
    q: searchText(search.q),
    only: searchOneOf(search.only, EVENT_FILTERS),
  }),
  component: lazyRouteComponent(() => import('./events-page'), 'EventDefinitionsPage'),
})

const properties = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/properties',
  validateSearch: (search: Record<string, unknown>): { q?: string | undefined; of?: Owner | undefined } => ({
    q: searchText(search.q),
    // The router reads a number in the address as one.
    of: searchOneOf(typeof search.of === 'number' ? String(search.of) : search.of, OWNERS),
  }),
  component: lazyRouteComponent(() => import('./properties-page'), 'PropertyDefinitionsPage'),
})

const warnings = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/ingestion-warnings',
  component: lazyRouteComponent(() => import('./warnings-page'), 'IngestionWarningsPage'),
})

export const routes = [events, properties, warnings] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    definitions: typeof routes
  }
}
