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

export const routes = [
  layout.addChildren([index, project, install, serverKeys, organization, members, account, security, apiKeys]),
] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    settings: typeof routes
  }
}
