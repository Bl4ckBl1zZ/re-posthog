import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchJson, searchOneOf, searchText } from '@/lib/search'

export const EVENT_TYPES = ['event_custom', 'event_posthog'] as const
export type EventType = (typeof EVENT_TYPES)[number]
/** Of a group type: its number. */
export const OWNERS = ['person', 'session', '0', '1', '2', '3', '4'] as const
export type Owner = (typeof OWNERS)[number]
const STATES = ['verified', 'unverified'] as const
type State = (typeof STATES)[number]

const isTags = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((tag) => typeof tag === 'string')

interface EventsSearch {
  q?: string | undefined
  only?: EventType | undefined
  status?: State | undefined
  tags?: string[] | undefined
  order?: 'name' | '-name' | 'last_seen_at' | '-last_seen_at' | undefined
  /** The window for a new one is open. */
  new?: true | undefined
}

const events = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/events',
  validateSearch: (search: Record<string, unknown>): EventsSearch => ({
    q: searchText(search.q),
    only: searchOneOf(search.only, EVENT_TYPES),
    // Older links have it among the types.
    status: searchOneOf(search.status, STATES) ?? (search.only === 'verified' ? 'verified' : undefined),
    tags: searchJson(search.tags, isTags),
    order: searchOneOf(search.order, ['name', '-name', 'last_seen_at', '-last_seen_at']),
    new: searchFlag(search.new) || undefined,
  }),
  component: lazyRouteComponent(() => import('./events-page'), 'EventDefinitionsPage'),
})

interface EditSearch {
  /** The panel to edit it is open. */
  edit?: true | undefined
}
const readEdit = (search: Record<string, unknown>): EditSearch => ({ edit: searchFlag(search.edit) || undefined })

const event = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/events/$definitionId',
  validateSearch: readEdit,
  component: lazyRouteComponent(() => import('./definition-page'), 'EventDefinitionPage'),
})

interface PropertiesSearch {
  q?: string | undefined
  of?: Owner | undefined
  status?: State | undefined
  tags?: string[] | undefined
  order?: 'name' | '-name' | undefined
}

const properties = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/properties',
  validateSearch: (search: Record<string, unknown>): PropertiesSearch => ({
    q: searchText(search.q),
    of: searchOneOf(search.of, OWNERS),
    status: searchOneOf(search.status, STATES),
    tags: searchJson(search.tags, isTags),
    order: searchOneOf(search.order, ['name', '-name']),
  }),
  component: lazyRouteComponent(() => import('./properties-page'), 'PropertyDefinitionsPage'),
})

const property = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/properties/$definitionId',
  validateSearch: readEdit,
  component: lazyRouteComponent(() => import('./definition-page'), 'PropertyDefinitionPage'),
})

const history = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/history',
  validateSearch: (search: Record<string, unknown>): { of?: 'properties' | undefined } => ({ of: searchOneOf(search.of, ['properties']) }),
  component: lazyRouteComponent(() => import('./history-page'), 'DefinitionHistoryPage'),
})

const warnings = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/ingestion-warnings',
  validateSearch: (search: Record<string, unknown>): { q?: string | undefined } => ({ q: searchText(search.q) }),
  component: lazyRouteComponent(() => import('./warnings-page'), 'IngestionWarningsPage'),
})

export const routes = [events, event, properties, property, history, warnings] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    definitions: typeof routes
  }
}
