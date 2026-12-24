import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'

const layout = createRoute({
  getParentRoute: () => projectRoute,
  path: 'settings',
  component: lazyRouteComponent(() => import('./layout'), 'SettingsLayout'),
})

const index = createRoute({
  getParentRoute: () => layout,
  path: '/',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/settings/project', params })
  },
})

const project = createRoute({
  getParentRoute: () => layout,
  path: 'project',
  component: lazyRouteComponent(() => import('./project-page'), 'ProjectPage'),
})
const filters = createRoute({
  getParentRoute: () => layout,
  path: 'filters',
  component: lazyRouteComponent(() => import('./filters-page'), 'FiltersPage'),
})
const autocapture = createRoute({
  getParentRoute: () => layout,
  path: 'autocapture',
  component: lazyRouteComponent(() => import('./capture-pages'), 'AutocapturePage'),
})
const recordings = createRoute({
  getParentRoute: () => layout,
  path: 'recordings',
  component: lazyRouteComponent(() => import('@/features/replay/settings-page'), 'SettingsPage'),
})
const persons = createRoute({
  getParentRoute: () => layout,
  path: 'persons',
  component: lazyRouteComponent(() => import('./persons-page'), 'PersonsPage'),
})

const retention = createRoute({
  getParentRoute: () => layout,
  path: 'retention',
  component: lazyRouteComponent(() => import('./retention-page'), 'RetentionPage'),
})
const activity = createRoute({
  getParentRoute: () => layout,
  path: 'activity',
  component: lazyRouteComponent(() => import('./activity-page'), 'ActivityPage'),
})
const install = createRoute({
  getParentRoute: () => layout,
  path: 'install',
  component: lazyRouteComponent(() => import('./install-page'), 'InstallPage'),
})
const serverKeys = createRoute({
  getParentRoute: () => layout,
  path: 'server-keys',
  component: lazyRouteComponent(() => import('./keys-pages'), 'ServerKeysPage'),
})
const organization = createRoute({
  getParentRoute: () => layout,
  path: 'organization',
  component: lazyRouteComponent(() => import('./organization-page'), 'OrganizationPage'),
})
const members = createRoute({
  getParentRoute: () => layout,
  path: 'members',
  component: lazyRouteComponent(() => import('./members-page'), 'MembersPage'),
})
const account = createRoute({
  getParentRoute: () => layout,
  path: 'account',
  component: lazyRouteComponent(() => import('./account-page'), 'AccountPage'),
})
const security = createRoute({
  getParentRoute: () => layout,
  path: 'security',
  component: lazyRouteComponent(() => import('./security-page'), 'SecurityPage'),
})
const apiKeys = createRoute({
  getParentRoute: () => layout,
  path: 'api-keys',
  component: lazyRouteComponent(() => import('./keys-pages'), 'ApiKeysPage'),
})

const connectedApps = createRoute({
  getParentRoute: () => layout,
  path: 'connected-apps',
  component: lazyRouteComponent(() => import('@/features/oauth/apps-page'), 'ConnectedAppsPage'),
})

export const routes = [
  layout.addChildren([
    index,
    project,
    filters,
    autocapture,
    recordings,
    persons,
    retention,
    install,
    serverKeys,
    organization,
    members,
    activity,
    account,
    security,
    apiKeys,
    connectedApps,
  ]),
] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    settings: typeof routes
  }
}
