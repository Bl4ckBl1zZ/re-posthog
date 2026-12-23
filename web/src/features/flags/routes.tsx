import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchNumber, searchOneOf, searchText } from '@/lib/search'

export const STATES = ['on', 'off', 'stale', 'archived', 'deleted'] as const
export const TYPES = ['boolean', 'multivariant', 'experiment', 'remote_config'] as const
export const ORDERS = ['key', '-key', 'created_at', '-created_at', 'updated_at', '-updated_at'] as const
export const TABS = ['overview', 'usage', 'schedule', 'test', 'code', 'history'] as const

export interface FlagsSearch {
  search?: string | undefined
  state?: (typeof STATES)[number] | undefined
  type?: (typeof TYPES)[number] | undefined
  tag?: string | undefined
  order?: (typeof ORDERS)[number] | undefined
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags',
  validateSearch: (search: Record<string, unknown>): FlagsSearch => ({
    search: searchText(search.search),
    state: searchOneOf(search.state, STATES),
    type: searchOneOf(search.type, TYPES),
    tag: searchText(search.tag),
    order: searchOneOf(search.order, ORDERS),
  }),
  component: lazyRouteComponent(() => import('./flags-page'), 'FlagsPage'),
})
const create = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags/new',
  validateSearch: (search: Record<string, unknown>): { from?: number | undefined } => ({ from: searchNumber(search.from) }),
  component: lazyRouteComponent(() => import('./edit-page'), 'NewFlagPage'),
})
const detail = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags/$flagId',
  validateSearch: (search: Record<string, unknown>): { tab?: (typeof TABS)[number] | undefined } => ({
    tab: searchOneOf(search.tab, TABS),
  }),
  component: lazyRouteComponent(() => import('./flag-page'), 'FlagPage'),
})
const edit = createRoute({
  getParentRoute: () => projectRoute,
  path: 'feature_flags/$flagId/edit',
  component: lazyRouteComponent(() => import('./edit-page'), 'EditFlagPage'),
})
const early = createRoute({
  getParentRoute: () => projectRoute,
  path: 'early_access_features',
  validateSearch: (search: Record<string, unknown>): { feature?: string | undefined; search?: string | undefined } => ({
    feature: searchText(search.feature),
    search: searchText(search.search),
  }),
  component: lazyRouteComponent(() => import('./early-page'), 'EarlyAccessPage'),
})

export const routes = [list, create, detail, edit, early] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    flags: typeof routes
  }
}
