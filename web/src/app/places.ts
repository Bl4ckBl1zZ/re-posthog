import { queryOptions, useQuery, useQueryClient } from '@tanstack/react-query'
import { useNavigate, useRouter, useRouterState } from '@tanstack/react-router'

import { useMutation } from '@/api/mutation'
import { request } from '@/api/request'
import { toast } from '@/components/toast'
import { type Me, meQuery, setCurrentOrganization } from '@/features/auth/api'

import type { OwnInvite } from './api'
import { pageInOther } from './place'
import { useCurrentProject, useMe } from './session'

export interface Place {
  id: number
  name: string
  /** The same page there. */
  href: string
  current: boolean
  /** Counts up with each new logo. Null without one. */
  picture: number | null
  tags: string[]
}

/**
 * Projects with the same tag stand together, and those without one come last. One with several tags stands at the first
 * of them. Without any tags there is one group, which has no name.
 */
export function byTag(projects: readonly Place[]): { tag: string | undefined; places: Place[] }[] {
  const groups = new Map<string, Place[]>()
  for (const place of projects) {
    const tag = place.tags[0] ?? ''
    groups.set(tag, [...(groups.get(tag) ?? []), place])
  }
  if (groups.size === 1 && groups.has('')) return [{ tag: undefined, places: [...projects] }]
  return [...groups]
    .sort(([a], [b]) => Number(a === '') - Number(b === '') || a.localeCompare(b))
    .map(([tag, places]) => ({ tag: tag === '' ? 'no tag' : tag, places }))
}

/** Environments and projects to go to. The page stays the same where there is one like it. */
export function usePlaces(): { environments: Place[]; projects: Place[]; others: Place[] } {
  const path = useRouterState({ select: (state) => state.location.pathname })
  const { organization, project, team } = useCurrentProject()
  const own = organization.teams.filter((item) => item.project_id === project.id)
  const environments = own.map(({ id, name }): Place => ({ id, name, href: pageInOther(path, id, true), current: id === team.id, picture: null, tags: [] }))
  const projects = organization.projects.flatMap(({ id, name, picture = null, tags = [] }): Place[] => {
    const first = organization.teams.find((item) => item.project_id === id)
    if (!first) return []
    const current = id === project.id
    return [{ id, name, href: current ? path : pageInOther(path, first.id, false), current, picture, tags }]
  })
  /** Every environment but this one, for the palette. */
  const others = organization.teams
    .filter(({ id }) => id !== team.id)
    .map((other): Place => {
      const name = organization.projects.find(({ id }) => id === other.project_id)?.name ?? other.name
      const isOneOfMany = organization.teams.filter((item) => item.project_id === other.project_id).length > 1
      return {
        id: other.id,
        name: isOneOfMany ? `${name}, ${other.name}` : name,
        href: pageInOther(path, other.id, other.project_id === project.id),
        current: false,
        picture: null,
        tags: [],
      }
    })
  return { environments: environments.length > 1 ? environments : [], projects, others }
}

const ownInvitesQuery = queryOptions({
  queryKey: ['own-invites'],
  queryFn: ({ signal }) => request<OwnInvite[]>('GET', '/api/users/@me/invites/', { signal }),
  staleTime: 5 * 60_000,
})

/** The organisations of this person, and those that have invited them. */
export function useOrganizations() {
  const client = useQueryClient()
  const navigate = useNavigate()
  const router = useRouter()
  const me = useMe()
  const { organization } = useCurrentProject()
  const invites = useQuery(ownInvitesQuery).data ?? []

  const show = async (next: Me) => {
    client.setQueryData(meQuery.queryKey, next)
    // The start page knows where to go, also when there is no project yet.
    await navigate({ to: '/' })
    await router.invalidate()
  }
  const change = useMutation({
    mutationFn: setCurrentOrganization,
    onSuccess: show,
    onError: (error) => toast.error('Could not change the organisation', error.message),
  })
  const accept = useMutation({
    mutationFn: async (invite: OwnInvite) => {
      await request('POST', `/api/users/@me/invites/${invite.id}/`)
      return client.fetchQuery({ ...meQuery, staleTime: 0 })
    },
    onSuccess: async (next, { organization_name }) => {
      toast.success(`You have joined ${organization_name}`)
      await show(next)
    },
    onError: (error) => toast.error('You could not join', error.message),
    onSettled: () => client.invalidateQueries({ queryKey: ownInvitesQuery.queryKey }),
  })
  const decline = useMutation({
    mutationFn: ({ id }: OwnInvite) => request('DELETE', `/api/users/@me/invites/${id}/`),
    onSuccess: (_, { organization_name }) => toast.success(`Invite to ${organization_name} declined`),
    onError: (error) => toast.error('The invite could not be declined', error.message),
    onSettled: () => client.invalidateQueries({ queryKey: ownInvitesQuery.queryKey }),
  })
  return {
    organizations: me.organizations.map(({ id, name }) => ({ id, name, current: id === organization.id })),
    invites,
    change: (id: string) => id !== organization.id && change.mutate(id),
    accept: accept.mutate,
    decline: decline.mutate,
  }
}
