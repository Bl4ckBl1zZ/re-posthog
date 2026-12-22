import type { QueryClient } from '@tanstack/react-query'
import { createRootRouteWithContext, createRoute, lazyRouteComponent, notFound, redirect } from '@tanstack/react-router'

import { ApiError } from '@/api/request'
import { type Me, meQuery, preflightQuery, setCurrentTeam } from '@/features/auth/api'

import { NotFoundPage, RootLayout } from './root'

/** The parents that features hang their routes on. The tree is put together in `router.tsx`. */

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
      const mustSetUp = !me.organization && me.organizations.length > 0 && !me.is_2fa_enabled
      if (mustSetUp && location.pathname !== '/two-factor') throw redirect({ to: '/two-factor' })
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
  beforeLoad: async ({ context: { queryClient, me }, params: { teamId } }) => {
    if (me.organization && findTeam(me, teamId) && me.team?.id === teamId) return { organization: me.organization }
    // Also changes the organisation if the project belongs to another one of this user.
    const next = await setCurrentTeam(teamId).catch((error: unknown) => {
      if (error instanceof ApiError && error.status >= 400 && error.status < 500) throw notFound()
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

/** The first page of a project: how to send events, until the first one has arrived. */
export const projectStartRoute = createRoute({
  getParentRoute: () => projectRoute,
  path: '/',
  beforeLoad: ({ context: { queryClient }, params }) => {
    const me = queryClient.getQueryData(meQuery.queryKey)
    const isNew = me && findTeam(me, params.teamId)?.ingested_event === false
    throw isNew
      ? redirect({ to: '/project/$teamId/settings/install', params })
      : redirect({ to: '/project/$teamId/dashboard', params })
  },
})

const IN_PROJECT = /^(activity|annotations|cohorts|dashboard|events|feature_flags|insights|persons?|replay|settings|sql)(\/|$)/

/** Links without a project, such as `/insights/abc`, open in the project used last. */
export const plainLinkRoute = createRoute({
  getParentRoute: () => signedInRoute,
  path: '/$',
  beforeLoad: ({ context: { me }, params: { _splat = '' }, location }) => {
    const team = currentTeam(me)
    if (!team || !IN_PROJECT.test(_splat)) throw notFound()
    throw redirect({ href: `/project/${team.id}${location.href}` })
  },
})
