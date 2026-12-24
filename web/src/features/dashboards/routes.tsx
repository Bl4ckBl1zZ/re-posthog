import { createRoute, lazyRouteComponent, notFound, redirect } from '@tanstack/react-router'

import { projectRoute, rootRoute } from '@/app/routes'
import { searchFlag, searchJson, searchNumber, searchOneOf, searchText } from '@/lib/search'

import type { DashboardFilters, VariableValues } from './api'
import { isResultFilter, type ResultFilter } from './result-filter'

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
  /** The group whose tab is open. */
  tab?: string | undefined
  /** One result that filters the other tiles. */
  result?: ResultFilter | undefined
  /** What a link opens: the page takes it out of the address again. */
  open?: 'sharing' | 'subscriptions' | undefined
  /** `new`, or the number of one of them. */
  subscription?: string | undefined
  /** `new`, or the number of a tile to edit or to go to. */
  tile?: string | undefined
  /** What a new tile is. */
  tileType?: TileType | undefined
  /** The short id of an insight to go to. */
  highlightInsightId?: string | undefined
}

const TILE_TYPES = ['text', 'image', 'button', 'widget', 'insight'] as const
export type TileType = (typeof TILE_TYPES)[number]

export const LIST_COLUMNS = ['name', 'tags', 'created_by', 'created_at', 'last_accessed_at', 'last_viewed_at'] as const
export interface DashboardsSearch {
  search?: string | undefined
  tab?: 'mine' | undefined
  pinned?: boolean | undefined
  shared?: boolean | undefined
  tags?: string[] | undefined
  /** The path of a folder. */
  folder?: string | undefined
  /** The number of a person. */
  created_by?: number | undefined
  sort?: (typeof LIST_COLUMNS)[number] | undefined
  descending?: boolean | undefined
  /** The window with the templates is open. */
  templates?: boolean | undefined
  /** The window for a new one is open. */
  new?: boolean | undefined
}

const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'string')

const home = createRoute({
  getParentRoute: () => projectRoute,
  path: 'home',
  component: lazyRouteComponent(() => import('./home-page'), 'HomePage'),
})

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'dashboard',
  validateSearch: (search: Record<string, unknown>): DashboardsSearch => ({
    search: searchText(search.search),
    tab: searchOneOf(search.tab, ['mine']),
    pinned: searchFlag(search.pinned),
    shared: searchFlag(search.shared),
    tags: searchJson(search.tags, isTexts),
    folder: searchText(search.folder),
    created_by: searchNumber(search.created_by),
    sort: searchOneOf(search.sort, LIST_COLUMNS),
    descending: searchFlag(search.descending),
    templates: searchFlag(search.templates),
    new: searchFlag(search.new),
  }),
  component: lazyRouteComponent(() => import('./dashboards-page'), 'DashboardsPage'),
})

/** An address of PostHog. In `redirects.ts` it would come after the page of one dashboard, which takes any name. */
const templates = createRoute({
  getParentRoute: () => projectRoute,
  path: 'dashboard/templates',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/dashboard', params, search: { templates: true }, replace: true })
  },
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
    // Links of PostHog have the longer names.
    filters: searchJson(search.filters ?? search.query_filters, isObject),
    variables: searchJson(search.variables ?? search.query_variables, isObject) as VariableValues | undefined,
    refresh: searchNumber(search.refresh),
    full: searchFlag(search.full),
    quick_filters: searchText(search.quick_filters),
    tab: searchText(search.tab),
    result: searchJson(search.result, isResultFilter),
    open: searchOneOf(search.open, ['sharing', 'subscriptions']),
    subscription: searchText(search.subscription),
    tile: searchText(search.tile),
    tileType: searchOneOf(search.tileType, TILE_TYPES),
    highlightInsightId: searchText(search.highlightInsightId),
  }),
  component: lazyRouteComponent(() => import('./dashboard-page'), 'DashboardPage'),
})

export const routes = [home, list, templates, one] as const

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
