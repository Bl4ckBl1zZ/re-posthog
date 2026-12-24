import { createRoute, lazyRouteComponent, notFound } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { type EventSearch, readEventSearch } from '@/features/events/event-search'
import { searchOneOf } from '@/lib/search'

import { readPeopleSearch } from './search'

export const PERSON_TABS = ['properties', 'events', 'recordings', 'logs', 'exceptions', 'surveys', 'cohorts', 'groups', 'flags', 'ids', 'history'] as const
export type PersonTab = (typeof PERSON_TABS)[number]
export const GROUP_TABS = ['overview', 'properties', 'events', 'recordings', 'people', 'flags', 'history'] as const
export type GroupTab = (typeof GROUP_TABS)[number]

/** Next to the tab, the address has what the list of events in it shows. */
type PersonSearch = EventSearch & { tab?: PersonTab | undefined }
type GroupSearch = EventSearch & { tab?: GroupTab | undefined }

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'persons',
  validateSearch: readPeopleSearch,
  component: lazyRouteComponent(() => import('./persons-page'), 'PersonsPage'),
})

const one = createRoute({
  getParentRoute: () => projectRoute,
  path: 'persons/$personId',
  validateSearch: (search: Record<string, unknown>): PersonSearch => ({
    ...readEventSearch(search),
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
  validateSearch: readPeopleSearch,
  component: lazyRouteComponent(() => import('./groups-page'), 'GroupsPage'),
})

const group = createRoute({
  getParentRoute: () => projectRoute,
  path: 'groups/$index/$groupKey',
  params: {
    parse: ({ index, groupKey }) => ({ index: parseIndex(index), groupKey }),
    stringify: ({ index, groupKey }) => ({ index: String(index), groupKey }),
  },
  validateSearch: (search: Record<string, unknown>): GroupSearch => ({
    ...readEventSearch(search),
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
