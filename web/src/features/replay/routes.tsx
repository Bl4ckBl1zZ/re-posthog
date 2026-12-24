import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchFlag, searchNumber, searchOneOf, searchText } from '@/lib/search'

import { BUILT_IN } from './api'
import { type Filters, readFilters } from './filters'
import { savedFilterOf } from './saved'

export interface ReplaySearch extends Filters {
  /** The open recording, as in PostHog. The first of the list without it. */
  sessionRecordingId?: string | undefined
  /** The saved filter that the filters are from. */
  savedFilterId?: string | undefined
  /** Seconds after the start of the open recording. */
  t?: number | undefined
  /** A time, such as that of an error. */
  at?: string | undefined
  /** Of links of PostHog, see below. */
  timestamp?: undefined
  filters?: undefined
}

/** Links of PostHog have all filters in one object. */
function theirFilters(value: unknown): Filters {
  let filters = value
  if (typeof filters === 'string') {
    try {
      filters = JSON.parse(filters)
    } catch {
      return {}
    }
  }
  if (typeof filters !== 'object' || filters === null || Array.isArray(filters)) return {}
  return savedFilterOf({ filters: filters as Record<string, unknown>, recording_count: 0 })?.search ?? {}
}

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay',
  validateSearch: (search: Record<string, unknown>): ReplaySearch => {
    const known = {
      ...readFilters(search),
      sessionRecordingId: searchText(search.sessionRecordingId),
      savedFilterId: searchText(search.savedFilterId),
      t: searchNumber(search.t),
      at: searchText(search.at) ?? searchText(search.timestamp),
      // They would stay in the address, and undo what somebody changes later.
      timestamp: undefined,
      filters: undefined,
    }
    return search.filters === undefined ? known : { ...known, ...theirFilters(search.filters) }
  },
  component: lazyRouteComponent(() => import('./list-page'), 'ListPage'),
})

export interface CollectionsSearch {
  search?: string | undefined
  pinned?: boolean | undefined
  /** Id of a user. */
  creator?: string | undefined
  /** When they were changed, as in the date picker. */
  from?: string | undefined
  to?: string | undefined
  /** Asks for the name of a new one. */
  new?: boolean | undefined
}

const playlists = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/playlists',
  validateSearch: (search: Record<string, unknown>): CollectionsSearch => ({
    search: searchText(search.search),
    pinned: searchFlag(search.pinned) || undefined,
    creator: searchText(search.creator),
    from: searchText(search.from),
    to: searchText(search.to),
    new: searchFlag(search.new) || undefined,
  }),
  component: lazyRouteComponent(() => import('./playlists-page'), 'PlaylistsPage'),
})

const playlist = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/playlists/$playlistId',
  validateSearch: (search: Record<string, unknown>): { sessionRecordingId?: string | undefined } => ({
    sessionRecordingId: searchText(search.sessionRecordingId),
  }),
  component: lazyRouteComponent(() => import('./playlist-page'), 'PlaylistPage'),
})

const builtIn = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/collections/$kind',
  validateSearch: (search: Record<string, unknown>): { sessionRecordingId?: string | undefined } => ({
    sessionRecordingId: searchText(search.sessionRecordingId),
  }),
  beforeLoad: ({ params }) => {
    if (searchOneOf(params.kind, BUILT_IN) === undefined) {
      throw redirect({ to: '/project/$teamId/replay/playlists', params: { teamId: params.teamId } })
    }
  },
  component: lazyRouteComponent(() => import('./playlist-page'), 'BuiltInPage'),
})

export interface KioskSearch {
  /** Part of an address that was visited. */
  page?: string | undefined
  from?: string | undefined
  /** Seconds of use. */
  min?: number | undefined
  flag?: string | undefined
  variant?: string | undefined
  /** Whether it plays. */
  on?: boolean | undefined
}

const kiosk = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/kiosk',
  validateSearch: (search: Record<string, unknown>): KioskSearch => ({
    page: searchText(search.page),
    from: searchText(search.from),
    min: searchNumber(search.min),
    flag: searchText(search.flag),
    variant: searchText(search.variant),
    on: searchFlag(search.on) || undefined,
  }),
  component: lazyRouteComponent(() => import('./kiosk-page'), 'KioskPage'),
})

const settings = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/settings',
  component: lazyRouteComponent(() => import('./settings-page'), 'SettingsPage'),
})

const recording = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/$sessionId',
  validateSearch: (search: Record<string, unknown>): { t?: number | undefined; at?: string | undefined } => ({
    /** Seconds after the start. */
    t: searchNumber(search.t),
    /** A time, such as that of an error. */
    at: searchText(search.at),
  }),
  component: lazyRouteComponent(() => import('./recording-page'), 'RecordingPage'),
})

/** Addresses of PostHog. In `redirects.ts` they would come after the page of one recording, which takes any id. */
const home = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/home',
  beforeLoad: ({ params, location }) => {
    throw redirect({ href: `/project/${params.teamId}/replay${location.searchStr}`, replace: true })
  },
})
const recent = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/recent',
  beforeLoad: ({ params, location }) => {
    throw redirect({ href: `/project/${params.teamId}/replay${location.searchStr}`, replace: true })
  },
})

export const routes = [list, playlists, playlist, builtIn, kiosk, settings, home, recent, recording] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    replay: typeof routes
  }
}
