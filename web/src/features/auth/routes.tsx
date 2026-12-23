import { createRoute, lazyRouteComponent, redirect } from '@tanstack/react-router'

import { rootRoute, signedInRoute } from '@/app/routes'

import { meQuery } from './api'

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
  if (url?.pathname === '/login') return undefined
  // `/.//evil.example` becomes `//evil.example`, which is another site again.
  if (url?.origin !== origin || url.pathname.startsWith('//')) return undefined
  return url.pathname + url.search + url.hash
}

const login = createRoute({
  getParentRoute: () => rootRoute,
  path: '/login',
  // `next` must always be in the result: the router keeps the unchecked value otherwise.
  validateSearch: (search: Record<string, unknown>): LoginSearch => ({ next: safeNext(search.next) }),
  beforeLoad: async ({ context: { queryClient }, search: { next } }) => {
    // Fails for someone who is not signed in, as it should.
    const me = await queryClient.ensureQueryData(meQuery).catch(() => null)
    if (me) throw redirect({ href: next ?? '/', replace: true })
  },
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

// The server puts these two addresses and `/verify_email/...` into its e-mails.
const reset = createRoute({
  getParentRoute: () => rootRoute,
  path: '/reset/$token',
  component: lazyRouteComponent(() => import('./reset-page'), 'ResetPage'),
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

const verifyEmail = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/verify_email/$token',
  component: lazyRouteComponent(() => import('./verify-email-page'), 'VerifyEmailPage'),
})

export const publicRoutes = [login, setup, requestReset, reset, invite] as const
export const signedInRoutes = [twoFactor, newProject, verifyEmail] as const
