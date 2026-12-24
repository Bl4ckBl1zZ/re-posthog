import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import type { QueryNode, QuerySpec } from '@/api/query'
import { projectRoute } from '@/app/routes'
import { searchFlag, searchJson, searchNumber, searchOneOf, searchText } from '@/lib/search'

const TYPES = ['TRENDS', 'FUNNELS', 'RETENTION', 'PATHS', 'STICKINESS', 'LIFECYCLE', 'SQL', 'JSON'] as const

const TABS = ['yours', 'alerts', 'notifications', 'history'] as const

export interface ListSearch {
  /** Without it, all insights. */
  tab?: (typeof TABS)[number] | undefined
  search?: string | undefined
  type?: (typeof TYPES)[number] | undefined
  favorited?: boolean | undefined
  tags?: string[] | undefined
  /** Numbers of the people who made them. */
  created_by?: number[] | undefined
  order?: string | undefined
  /** From 1. */
  page?: number | undefined
  /** Of links from before, see below. */
  mine?: undefined
  tag?: undefined
}

const ORDERS = ['name', 'created_by', 'created_at', 'last_modified_at', 'last_viewed_at'].flatMap((column) => [column, `-${column}`])
const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'string')
const isNumbers = (value: unknown): value is number[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'number')
/** Links from before had one tag as `tag`. */
const tagsOf = ({ tags, tag }: Record<string, unknown>) => {
  const one = searchText(tag)
  return searchJson(tags, isTexts) ?? (one === undefined ? undefined : [one])
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'insights',
  validateSearch: (search: Record<string, unknown>): ListSearch => ({
    tab: searchOneOf(search.tab, TABS) ?? (searchFlag(search.mine) ? 'yours' : undefined),
    // Read here and above. They would stay in the address, and come back when the others go.
    mine: undefined,
    tag: undefined,
    search: searchText(search.search),
    type: searchOneOf(search.type, TYPES),
    favorited: searchFlag(search.favorited),
    tags: tagsOf(search),
    created_by: searchJson(search.created_by, isNumbers),
    order: searchOneOf(search.order, ORDERS),
    page: searchNumber(search.page),
  }),
  component: lazyRouteComponent(() => import('./insights-page'), 'InsightsPage'),
})

const isQuery = (value: unknown): value is QueryNode =>
  typeof value === 'object' && value !== null && 'kind' in value && typeof value.kind === 'string'

export interface EditorSearch {
  /** A query that is not saved. */
  q?: QueryNode | undefined
}

export interface NewSearch extends EditorSearch, Pick<ListSearch, 'type'> {
  /** Save puts the insight on this dashboard and goes back to it. */
  dashboard?: number | undefined
  /** What it is called until somebody changes that. */
  name?: string | undefined
  /** A form of chart, such as `WorldMap`, for a new insight without `q`. */
  display?: string | undefined
}

const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'insights/new',
  validateSearch: (search: Record<string, unknown>): NewSearch => ({
    type: searchOneOf(search.type, TYPES),
    q: searchJson(search.q, isQuery),
    dashboard: searchNumber(search.dashboard),
    name: searchText(search.name),
    display: searchText(search.display),
  }),
  component: lazyRouteComponent(() => import('./insight-page'), 'NewInsightPage'),
})

/** The dashboard that an insight was opened from, with the filters and variables that count there. */
export type DashboardOverrides = Pick<QuerySpec, 'filtersOverride' | 'variablesOverride'> & { id?: number | undefined }

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)
const isOverrides = (value: unknown): value is DashboardOverrides =>
  isObject(value) &&
  [value.filtersOverride, value.variablesOverride].every((part) => part === undefined || isObject(part)) &&
  (value.id === undefined || typeof value.id === 'number')

/** PostHog writes the number alone. */
function searchDashboard(value: unknown): DashboardOverrides | undefined {
  const id = searchNumber(value)
  return id === undefined ? searchJson(value, isOverrides) : { id }
}

/** Shows the insight. The pages below it stay on the same page and only say what is open. */
const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'insights/$shortId',
  validateSearch: (search: Record<string, unknown>): EditorSearch & { dashboard?: DashboardOverrides | undefined } => ({
    q: searchJson(search.q, isQuery),
    dashboard: searchDashboard(search.dashboard),
  }),
  component: lazyRouteComponent(() => import('./insight-page'), 'InsightPage'),
})
const view = createRoute({ getParentRoute: () => one, path: '/' })
const edit = createRoute({ getParentRoute: () => one, path: 'edit' })
const alerts = createRoute({ getParentRoute: () => one, path: 'alerts' })
const subscriptions = createRoute({ getParentRoute: () => one, path: 'subscriptions' })
const sharing = createRoute({ getParentRoute: () => one, path: 'sharing' })

export const routes = [list, create, one.addChildren([view, edit, alerts, subscriptions, sharing])] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    insights: typeof routes
  }
}
