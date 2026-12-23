import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchJson, searchOneOf, searchText } from '@/lib/search'

import { type AttributeFilter, type Level, LEVELS } from './api'

const isTexts = (value: unknown): value is string[] =>
  Array.isArray(value) && value.every((item) => typeof item === 'string')
const isLevels = (value: unknown): value is Level[] =>
  isTexts(value) && value.every((item) => (LEVELS as readonly string[]).includes(item))
const isFilters = (value: unknown): value is AttributeFilter[] =>
  Array.isArray(value) &&
  value.every(
    (item: unknown) =>
      typeof item === 'object' && item !== null && 'key' in item && 'type' in item && typeof item.key === 'string',
  )

/** What both pages have in their address. */
interface SharedSearch {
  from?: string | undefined
  to?: string | undefined
  services?: string[] | undefined
  filters?: AttributeFilter[] | undefined
  session?: string | undefined
}
export interface LogsSearch extends SharedSearch {
  q?: string | undefined
  levels?: Level[] | undefined
  person?: string | undefined
  live?: boolean | undefined
  /** Attributes with a column of their own, such as `attributes.user`. */
  columns?: string[] | undefined
  show?: 'patterns' | undefined
  /** The log next to the list. */
  open?: string | undefined
}
interface TracesSearch extends SharedSearch {
  order?: 'timestamp' | 'duration' | undefined
  errors?: boolean | undefined
}

const shared = (search: Record<string, unknown>): SharedSearch => ({
  from: searchText(search.from),
  to: searchText(search.to),
  services: searchJson(search.services, isTexts),
  filters: searchJson(search.filters, isFilters),
  session: searchText(search.session),
})

const logs = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs',
  validateSearch: (search: Record<string, unknown>): LogsSearch => ({
    ...shared(search),
    q: searchText(search.q),
    levels: searchJson(search.levels, isLevels),
    person: searchText(search.person),
    live: searchFlag(search.live),
    columns: searchJson(search.columns, isTexts),
    show: searchOneOf(search.show, ['patterns']),
    open: searchText(search.open),
  }),
  component: lazyRouteComponent(() => import('./logs-page'), 'LogsPage'),
})

const settings = createRoute({
  getParentRoute: () => projectRoute,
  path: 'logs/settings',
  component: lazyRouteComponent(() => import('./settings-page'), 'LogsSettingsPage'),
})

const traces = createRoute({
  getParentRoute: () => projectRoute,
  path: 'traces',
  validateSearch: (search: Record<string, unknown>): TracesSearch => ({
    ...shared(search),
    order: searchOneOf(search.order, ['timestamp', 'duration']),
    errors: searchFlag(search.errors),
  }),
  component: lazyRouteComponent(() => import('./traces-page'), 'TracesPage'),
})

const trace = createRoute({
  getParentRoute: () => projectRoute,
  path: 'traces/$traceId',
  validateSearch: (search: Record<string, unknown>): { span?: string | undefined } => ({ span: searchText(search.span) }),
  component: lazyRouteComponent(() => import('./trace-page'), 'TracePage'),
})

export const routes = [logs, settings, traces, trace] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    logs: typeof routes
  }
}
