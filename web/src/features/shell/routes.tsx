import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

/** The start page of those who have chosen it for "Home". */
const search = createRoute({
  getParentRoute: () => projectRoute,
  path: 'search',
  component: lazyRouteComponent(() => import('./search-page'), 'SearchPage'),
})

/** Has the menu of the settings beside it, as it is one of them. */
const settings = createRoute({
  getParentRoute: () => projectRoute,
  id: 'settings-of-the-frame',
  component: lazyRouteComponent(() => import('@/features/settings/layout'), 'SettingsLayout'),
})

const notifications = createRoute({
  getParentRoute: () => settings,
  path: 'settings/notifications',
  component: lazyRouteComponent(() => import('./notifications-page'), 'NotificationsPage'),
})

export const routes = [search, settings.addChildren([notifications])] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    shell: typeof routes
  }
}
