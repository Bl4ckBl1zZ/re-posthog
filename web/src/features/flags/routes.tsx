import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchJson, searchNumber, searchOneOf, searchText } from '@/lib/search'

export const STATES = ['on', 'off', 'stale', 'archived', 'deleted'] as const
export const TYPES = ['boolean', 'multivariant', 'experiment', 'remote_config'] as const
export const RUNTIMES = ['all', 'client', 'server'] as const
export const ORDERS = [
  'key',
  '-key',
  'created_at',
  '-created_at',
  'updated_at',
  '-updated_at',
  'created_by',
  '-created_by',
  'active',
  '-active',
] as const
export const LIST_TABS = ['overview', 'projects', 'history'] as const
export const TABS = [
  'overview',
  'usage',
  'projects',
  'schedule',
  'history',
  'feedback',
  'experiments',
  'test',
  'code',
] as const

const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'string')
const isIds = (value: unknown): value is number[] => Array.isArray(value) && value.length > 0 && value.every((item) => typeof item === 'number')

export interface FlagsSearch {
  tab?: (typeof LIST_TABS)[number] | undefined
  search?: string | undefined
  state?: (typeof STATES)[number] | undefined
  type?: (typeof TYPES)[number] | undefined
  /** Ids of those who made them. */
  by?: number[] | undefined
  tags?: string[] | undefined
  without?: string[] | undefined
  runtime?: (typeof RUNTIMES)[number] | undefined
  order?: (typeof ORDERS)[number] | undefined
  /** From 1 on. */
  page?: number | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags',
  validateSearch: (search: Record<string, unknown>): FlagsSearch => ({
    tab: searchOneOf(search.tab, LIST_TABS),
    search: searchText(search.search),
    state: searchOneOf(search.state, STATES),
    type: searchOneOf(search.type, TYPES),
    by: searchJson(search.by, isIds),
    tags: searchJson(search.tags, isTexts),
    without: searchJson(search.without, isTexts),
    runtime: searchOneOf(search.runtime, RUNTIMES),
    order: searchOneOf(search.order, ORDERS),
    page: searchNumber(search.page),
  }),
  component: lazyRouteComponent(() => import('./flags-page'), 'FlagsPage'),
})
const templates = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags/templates',
  component: lazyRouteComponent(() => import('./templates-page'), 'TemplatesPage'),
})

export interface NewFlagSearch {
  /** Id of the flag to start from. */
  from?: number | undefined
  template?: string | undefined
}
const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags/new',
  validateSearch: (search: Record<string, unknown>): NewFlagSearch => ({
    from: searchNumber(search.from),
    template: searchText(search.template),
  }),
  component: lazyRouteComponent(() => import('./edit-page'), 'NewFlagPage'),
})

export interface FlagSearch {
  tab?: (typeof TABS)[number] | undefined
  /** Time range of the usage. */
  date_from?: string | undefined
  date_to?: string | undefined
}
const detail = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags/$flagId',
  validateSearch: (search: Record<string, unknown>): FlagSearch => ({
    tab: searchOneOf(search.tab, TABS),
    date_from: searchText(search.date_from),
    date_to: searchText(search.date_to),
  }),
  component: lazyRouteComponent(() => import('./flag-page'), 'FlagPage'),
})
const edit = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags/$flagId/edit',
  component: lazyRouteComponent(() => import('./edit-page'), 'EditFlagPage'),
})

export interface EarlySearch {
  search?: string | undefined
  /** Older links: the id of a feature, or a new one. They lead to its page. */
  feature?: string | undefined
  new?: boolean | undefined
}
const early = createRoute({
  getParentRoute: () => projectRoute,
  path: 'early_access_features',
  validateSearch: (search: Record<string, unknown>): EarlySearch => ({
    search: searchText(search.search),
    feature: searchText(search.feature),
    new: searchFlag(search.new),
  }),
  beforeLoad: ({ search, params }) => {
    if (search.feature !== undefined) {
      throw redirect({
        to: '/project/$teamId/early_access_features/$featureId',
        params: { teamId: params.teamId, featureId: search.feature },
        search: {},
        replace: true,
      })
    }
    if (search.new) {
      throw redirect({ to: '/project/$teamId/early_access_features/new', params: { teamId: params.teamId }, replace: true })
    }
  },
  component: lazyRouteComponent(() => import('./early-page'), 'EarlyAccessPage'),
})
const newEarly = createRoute({
  getParentRoute: () => projectRoute,
  path: 'early_access_features/new',
  component: lazyRouteComponent(() => import('./early-feature'), 'NewFeaturePage'),
})

export interface EarlyFeatureSearch {
  edit?: boolean | undefined
  users?: 'in' | 'out' | undefined
}
const oneEarly = createRoute({
  getParentRoute: () => projectRoute,
  path: 'early_access_features/$featureId',
  validateSearch: (search: Record<string, unknown>): EarlyFeatureSearch => ({
    edit: searchFlag(search.edit),
    users: searchOneOf(search.users, ['in', 'out']),
  }),
  component: lazyRouteComponent(() => import('./early-feature'), 'FeaturePage'),
})

export const routes = [list, templates, create, detail, edit, early, newEarly, oneEarly] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    flags: typeof routes
  }
}
