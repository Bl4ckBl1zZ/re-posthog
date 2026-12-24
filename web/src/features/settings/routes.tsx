import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { projectRoute } from '@/app/routes'
import { searchOneOf } from '@/lib/search'

import { activitySearch } from './activity-search'
import { ONBOARDING_STEPS, type OnboardingStep } from './onboarding-steps'

const layout = createRoute({
  getParentRoute: () => projectRoute,
  path: 'settings',
  component: lazyRouteComponent(() => import('./layout'), 'SettingsLayout'),
})

const index = createRoute({
  getParentRoute: () => layout,
  path: '/',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/settings/install', params, replace: true })
  },
})

const install = createRoute({
  getParentRoute: () => layout,
  path: 'install',
  component: lazyRouteComponent(() => import('./general-page'), 'GeneralPage'),
})

const project = createRoute({
  getParentRoute: () => layout,
  path: 'project',
  component: lazyRouteComponent(() => import('./project-page'), 'ProjectPage'),
})

const errorTracking = createRoute({
  getParentRoute: () => layout,
  path: 'error-tracking',
  component: lazyRouteComponent(() => import('./product-pages'), 'ErrorTrackingPage'),
})

const experiments = createRoute({
  getParentRoute: () => layout,
  path: 'experiments',
  component: lazyRouteComponent(() => import('./product-pages'), 'ExperimentsPage'),
})

const featureFlags = createRoute({
  getParentRoute: () => layout,
  path: 'feature-flags',
  component: lazyRouteComponent(() => import('./product-pages'), 'FeatureFlagsPage'),
})

const productAnalytics = createRoute({
  getParentRoute: () => layout,
  path: 'product-analytics',
  component: lazyRouteComponent(() => import('./analytics-page'), 'AnalyticsPage'),
})

const recordings = createRoute({
  getParentRoute: () => layout,
  path: 'recordings',
  component: lazyRouteComponent(() => import('@/features/replay/settings-page'), 'SettingsPage'),
})

const surveys = createRoute({
  getParentRoute: () => layout,
  path: 'surveys',
  component: lazyRouteComponent(() => import('./product-pages'), 'SurveysPage'),
})

const webAnalytics = createRoute({
  getParentRoute: () => layout,
  path: 'web-analytics',
  component: lazyRouteComponent(() => import('./product-pages'), 'WebAnalyticsPage'),
})

const autocapture = createRoute({
  getParentRoute: () => layout,
  path: 'autocapture',
  component: lazyRouteComponent(() => import('./product-pages'), 'AutocapturePage'),
})

const privacy = createRoute({
  getParentRoute: () => layout,
  path: 'privacy',
  component: lazyRouteComponent(() => import('./product-pages'), 'PrivacyPage'),
})

const serverKeys = createRoute({
  getParentRoute: () => layout,
  path: 'server-keys',
  component: lazyRouteComponent(() => import('./keys-pages'), 'ServerKeysPage'),
})

const dangerZone = createRoute({
  getParentRoute: () => layout,
  path: 'danger-zone',
  component: lazyRouteComponent(() => import('./danger-page'), 'DangerZonePage'),
})

const organization = createRoute({
  getParentRoute: () => layout,
  path: 'organization',
  component: lazyRouteComponent(() => import('./organization-page'), 'OrganizationPage'),
})

const organizationAuthentication = createRoute({
  getParentRoute: () => layout,
  path: 'organization-authentication',
  component: lazyRouteComponent(() => import('./organization-page'), 'OrganizationAuthenticationPage'),
})

const members = createRoute({
  getParentRoute: () => layout,
  path: 'members',
  component: lazyRouteComponent(() => import('./members-page'), 'MembersPage'),
})

const organizationSecurity = createRoute({
  getParentRoute: () => layout,
  path: 'organization-security',
  component: lazyRouteComponent(() => import('./organization-page'), 'OrganizationSecurityPage'),
})

const organizationDangerZone = createRoute({
  getParentRoute: () => layout,
  path: 'organization-danger-zone',
  component: lazyRouteComponent(() => import('./organization-page'), 'OrganizationDangerZonePage'),
})

const account = createRoute({
  getParentRoute: () => layout,
  path: 'account',
  component: lazyRouteComponent(() => import('./account-page'), 'AccountPage'),
})

const customization = createRoute({
  getParentRoute: () => layout,
  path: 'customization',
  component: lazyRouteComponent(() => import('./account-page'), 'CustomizationPage'),
})

const apiKeys = createRoute({
  getParentRoute: () => layout,
  path: 'api-keys',
  component: lazyRouteComponent(() => import('./keys-pages'), 'ApiKeysPage'),
})

const accountDangerZone = createRoute({
  getParentRoute: () => layout,
  path: 'account-danger-zone',
  component: lazyRouteComponent(() => import('./account-page'), 'DeleteAccountPage'),
})

const accessControl = createRoute({
  getParentRoute: () => layout,
  path: 'access-control',
  component: lazyRouteComponent(() => import('./access-page'), 'AccessControlPage'),
})
const activity = createRoute({
  getParentRoute: () => layout,
  path: 'activity',
  validateSearch: activitySearch,
  component: lazyRouteComponent(() => import('./activity-page'), 'ActivityPage'),
})

// Pages that were taken apart. Links to them are still in bookmarks and mails.
const filters = createRoute({
  getParentRoute: () => layout,
  path: 'filters',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/settings/project', params, hash: 'internal-user-filtering', replace: true })
  },
})
const persons = createRoute({
  getParentRoute: () => layout,
  path: 'persons',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/settings/product-analytics', params, hash: 'person-display-name', replace: true })
  },
})
const retention = createRoute({
  getParentRoute: () => layout,
  path: 'retention',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/settings/product-analytics', params, hash: 'project-events-retention', replace: true })
  },
})
const security = createRoute({
  getParentRoute: () => layout,
  path: 'security',
  beforeLoad: ({ params }) => {
    throw redirect({ to: '/project/$teamId/settings/account', params, hash: '2fa', replace: true })
  },
})

const eventFiltering = createRoute({
  getParentRoute: () => projectRoute,
  path: 'data-management/event-filtering',
  component: lazyRouteComponent(() => import('./event-filter-page'), 'EventFilterPage'),
})

const onboarding = createRoute({
  getParentRoute: () => projectRoute,
  path: 'onboarding',
  validateSearch: (search: Record<string, unknown>): { step?: OnboardingStep | undefined } => ({ step: searchOneOf(search.step, ONBOARDING_STEPS) }),
  component: lazyRouteComponent(() => import('./onboarding-page'), 'OnboardingPage'),
})

const connectedApps = createRoute({
  getParentRoute: () => layout,
  path: 'connected-apps',
  component: lazyRouteComponent(() => import('@/features/oauth/apps-page'), 'ConnectedAppsPage'),
})

export const routes = [
  layout.addChildren([
    index,
    install,
    project,
    errorTracking,
    experiments,
    featureFlags,
    productAnalytics,
    recordings,
    surveys,
    webAnalytics,
    autocapture,
    privacy,
    serverKeys,
    dangerZone,
    organization,
    organizationAuthentication,
    members,
    organizationSecurity,
    organizationDangerZone,
    account,
    customization,
    apiKeys,
    accountDangerZone,
    accessControl,
    activity,
    filters,
    persons,
    retention,
    security,
    connectedApps,
  ]),
  eventFiltering,
  onboarding,
] as const

declare module '@/app/routes' {
  interface FeatureRoutes {
    settings: typeof routes
  }
}
