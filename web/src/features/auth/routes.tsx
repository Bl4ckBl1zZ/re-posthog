import { createRoute, lazyRouteComponent } from '@tanstack/react-router'

import { rootRoute, signedInRoute } from '@/app/routes'

const pages = () => import('./pages')

interface LoginSearch {
  /** Where to go after signing in. Only paths of this app. */
  next?: string | undefined
}

/** `//evil.example` and `/\evil.example` leave this site, so the whole address is checked. */
export function safeNext(value: unknown): string | undefined {
  if (typeof value !== 'string' || !value.startsWith('/')) return undefined
  const { origin } = window.location
  const url = URL.canParse(value, origin) ? new URL(value, origin) : null
  return url?.origin === origin ? url.pathname + url.search + url.hash : undefined
}

const login = createRoute({
  getParentRoute: () => rootRoute,
  path: '/login',
  // `next` must always be in the result: the router keeps the unchecked value otherwise.
  validateSearch: (search: Record<string, unknown>): LoginSearch => ({ next: safeNext(search.next) }),
  component: lazyRouteComponent(pages, 'LoginPage'),
})

const setup = createRoute({
  getParentRoute: () => rootRoute,
  path: '/setup',
  component: lazyRouteComponent(pages, 'SetupPage'),
})

const requestReset = createRoute({
  getParentRoute: () => rootRoute,
  path: '/reset',
  component: lazyRouteComponent(pages, 'RequestResetPage'),
})

// The addresses of both links are those of PostHog, so links that were sent before stay valid.
const reset = createRoute({
  getParentRoute: () => rootRoute,
  path: '/reset/$user/$token',
  component: lazyRouteComponent(pages, 'ResetPage'),
})

const invite = createRoute({
  getParentRoute: () => rootRoute,
  path: '/signup/$token',
  component: lazyRouteComponent(pages, 'InvitePage'),
})

const twoFactor = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/two-factor',
  component: lazyRouteComponent(pages, 'RequiredTwoFactorPage'),
})

const newProject = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/new-project',
  component: lazyRouteComponent(pages, 'NewProjectPage'),
})

export const publicRoutes = [login, setup, requestReset, reset, invite] as const
export const signedInRoutes = [twoFactor, newProject] as const
