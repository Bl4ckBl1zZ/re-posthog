import { createRoute, lazyRouteComponent, notFound } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import type { PropertyFilter } from '@/components/property-filter'
import { searchJson, searchOneOf, searchText } from '@/lib/search'

export const PERSON_TABS = ['properties', 'events', 'recordings', 'groups', 'cohorts', 'flags', 'ids'] as const
export type PersonTab = (typeof PERSON_TABS)[number]
export const GROUP_TABS = ['properties', 'events', 'people'] as const
export type GroupTab = (typeof GROUP_TABS)[number]

const isFilters = (value: unknown): value is PropertyFilter[] =>
  Array.isArray(value) && value.every((item) => typeof item === 'object' && item !== null && 'type' in item)

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'persons',
  validateSearch: (search: Record<string, unknown>): { q?: string | undefined; filters?: PropertyFilter[] | undefined } => ({
    q: searchText(search.q),
    filters: searchJson(search.filters, isFilters),
  }),
  component: lazyRouteComponent(() => import('./persons-page'), 'PersonsPage'),
})

const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'persons/$personId',
  validateSearch: (search: Record<string, unknown>): { tab?: PersonTab | undefined } => ({
    tab: searchOneOf(search.tab, PERSON_TABS),
  }),
  component: lazyRouteComponent(() => import('./person-page'), 'PersonPage'),
})

/** PostHog's address of the person with a distinct id. */
const byDistinctId = createRoute({
  getParentRoute: () => projectRoute,
  path: 'person/$distinctId',
  component: lazyRouteComponent(() => import('./person-of-id-page'), 'PersonOfIdPage'),
})

const parseIndex = (text: string) => {
  if (!/^[0-4]$/.test(text)) throw notFound()
  return Number(text)
}

const groups = createRoute({
  getParentRoute: () => projectRoute,
  path: 'groups',
  component: lazyRouteComponent(() => import('./groups-page'), 'AllGroupsPage'),
})

const groupsOfType = createRoute({
  getParentRoute: () => projectRoute,
  path: 'groups/$index',
  params: {
    parse: ({ index }) => ({ index: parseIndex(index) }),
    stringify: ({ index }) => ({ index: String(index) }),
  },
  validateSearch: (search: Record<string, unknown>): { q?: string | undefined } => ({ q: searchText(search.q) }),
  component: lazyRouteComponent(() => import('./groups-page'), 'GroupsPage'),
})

const group = createRoute({
  getParentRoute: () => projectRoute,
  path: 'groups/$index/$groupKey',
  params: {
    parse: ({ index, groupKey }) => ({ index: parseIndex(index), groupKey }),
    stringify: ({ index, groupKey }) => ({ index: String(index), groupKey }),
  },
  validateSearch: (search: Record<string, unknown>): { tab?: GroupTab | undefined } => ({
    tab: searchOneOf(search.tab, GROUP_TABS),
  }),
  component: lazyRouteComponent(() => import('./group-page'), 'GroupPage'),
})

export const routes = [list, one, byDistinctId, groups, groupsOfType, group] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    persons: typeof routes
  }
}
