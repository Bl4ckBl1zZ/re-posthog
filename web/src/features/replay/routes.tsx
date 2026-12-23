import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchNumber, searchText } from '@/lib/search'

import { readFilters } from './filters'

const list = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay',
  validateSearch: readFilters,
  component: lazyRouteComponent(() => import('./list-page'), 'ListPage'),
})

const playlists = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/playlists',
  component: lazyRouteComponent(() => import('./playlists-page'), 'PlaylistsPage'),
})

const playlist = createRoute({
  getParentRoute: () => projectRoute,
  path: 'replay/playlists/$playlistId',
  component: lazyRouteComponent(() => import('./playlist-page'), 'PlaylistPage'),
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

export const routes = [list, playlists, playlist, settings, recording] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    replay: typeof routes
  }
}
