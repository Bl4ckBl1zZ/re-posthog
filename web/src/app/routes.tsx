import type { QueryClient } from '@tanstack/react-query'
import { createRootRouteWithContext, createRoute, lazyRouteComponent, notFound, redirect } from '@tanstack/react-router'

import { ApiError } from '@/api/request'
import { LEVELS, type Me, meQuery, preflightQuery, setCurrentTeam } from '@/features/auth/api'
import { homeQuery } from '@/features/dashboards/api'
import { environmentQuery } from '@/features/settings/api'

import { inProject } from './place'
import { homePath, readPrefs } from './prefs'
import { findRedirect, withOldSearch } from './redirects'
import { NotFound, NotFoundPage, RootLayout } from './root'
import { adoptTheme } from './theme'

/** The parents that features hang their routes on. The tree is put together in `router.tsx`. */

/**
 * The type of the pages of each feature, so that links are checked. Each `routes.tsx` adds its own
 * line, as in the README.
 */
// eslint-disable-next-line @typescript-eslint/no-empty-object-type -- filled by the features
export interface FeatureRoutes {}

export const rootRoute = createRootRouteWithContext<{ queryClient: QueryClient }>()({
  component: RootLayout,
  notFoundComponent: NotFoundPage,
})

/** Pages that need a signed-in user, without the frame of a project. */
export const signedInRoute = createRoute({
  getParentRoute: () => rootRoute,
  id: 'signed-in',
  beforeLoad: async ({ context: { queryClient }, location }) => {
    try {
      const me = await queryClient.ensureQueryData(meQuery)
      adoptTheme(me.settings?.theme)
      const mustSetUp =
        !me.organization && !me.organization_refusal && me.organizations.length > 0 && !me.is_2fa_enabled
      // A second factor needs a confirmed address, so its link has to work before.
      if (mustSetUp && !/^\/(two-factor|verify_email\/.*)$/.test(location.pathname)) throw redirect({ to: '/two-factor' })
      return { me }
    } catch (error) {
      if (!(error instanceof ApiError) || error.status !== 401) throw error
      const { initiated } = await queryClient.ensureQueryData(preflightQuery)
      if (!initiated) throw redirect({ to: '/setup' })
      throw redirect({ to: '/login', search: location.href === '/' ? {} : { next: location.href } })
    }
  },
})

function findTeam(me: Me, teamId: number) {
  return me.organization?.teams.find(({ id }) => id === teamId)
}

/** Every page of a project, inside the navigation frame. The id is that of the environment. */
export const projectRoute = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/project/$teamId',
  params: {
    parse: ({ teamId }) => {
      if (!/^\d+$/.test(teamId)) throw notFound()
      return { teamId: Number(teamId) }
    },
    stringify: ({ teamId }) => ({ teamId: String(teamId) }),
  },
  beforeLoad: async ({ context: { queryClient, me }, params: { teamId }, preload }) => {
    const known = me.organization && findTeam(me, teamId) ? me.organization : null
    if (known && me.team?.id === teamId) return { organization: known }
    // Pointing at a link is no visit: the server must not remember it.
    if (preload) {
      if (known) return { organization: known }
      throw notFound()
    }
    // Also changes the organisation if the project belongs to another one of this user.
    const next = await setCurrentTeam(teamId).catch((error: unknown) => {
      if (error instanceof ApiError && error.attr === 'set_current_team') throw notFound()
      throw error
    })
    if (!next.organization || !findTeam(next, teamId)) throw notFound()
    queryClient.setQueryData(meQuery.queryKey, next)
    return { organization: next.organization }
  },
  component: lazyRouteComponent(() => import('./shell'), 'Shell'),
})

/** Opens the project used last. Someone without one is asked to make it. */
export const startRoute = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/',
  beforeLoad: ({ context: { me } }) => {
    const team = currentTeam(me)
    throw team ? redirect({ to: '/project/$teamId', params: { teamId: team.id } }) : redirect({ to: '/new-project' })
  },
})

function currentTeam(me: Me) {
  return (me.team && findTeam(me, me.team.id)) ?? me.organization?.teams[0]
}

/** The first page of a project: the first steps, until somebody has done or skipped them or an event has arrived. */
export const projectStartRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: '/',
  beforeLoad: async ({ context: { queryClient, organization }, params }) => {
    // The dashboards open as well if this cannot be read.
    const environment = await queryClient.fetchQuery(environmentQuery(Number(params.teamId))).catch(() => undefined)
    const teamId = Number(params.teamId)
    if (environment?.ingested_event === false && environment.settings.onboarding_done !== true) {
      const project = organization.projects.find(({ environments }) => environments.some(({ id }) => id === teamId))
      // Only administrators can take the steps. The others see how to send events.
      const mayTake = (project?.effective_membership_level ?? 0) >= LEVELS.admin
      throw redirect({ to: mayTake ? '/project/$teamId/onboarding' : '/project/$teamId/settings/install', params })
    }
    // Each person can choose another page for "Home".
    const prefs = readPrefs(queryClient.getQueryData(meQuery.queryKey))
    const home = prefs.home === 'dashboard' ? await queryClient.fetchQuery(homeQuery(teamId)).catch(() => undefined) : undefined
    throw redirect({ href: inProject(teamId, homePath(prefs, home?.primary_dashboard)), replace: true })
  },
})

/** Old addresses of PostHog, and addresses of pages that do not exist. */
export const unknownPageRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: '/$',
  beforeLoad: ({ params: { teamId, _splat = '' }, location }) => {
    const target = findRedirect(_splat)
    if (target !== undefined) throw redirect({ href: `/project/${teamId}/${withOldSearch(target, location.searchStr, location.hash)}`, replace: true })
  },
  component: NotFound,
})

/** Links without a project, such as `/insights/abc`, open in the project used last. */
export const plainLinkRoute = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/$',
  beforeLoad: ({ context: { me }, params: { _splat = '' }, location }) => {
    const team = currentTeam(me)
    if (!team || /^project(\/|$)/.test(_splat)) throw notFound()
    throw redirect({ href: `/project/${team.id}${location.href}`, replace: true })
  },
})
