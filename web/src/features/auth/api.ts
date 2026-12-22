import { queryOptions } from '@tanstack/react-query'

import { request } from '@/api/request'

// Shapes assumed from PostHog's API. See "Assumed API" in web/README.md.

/** Levels as in PostHog. */
export const LEVELS = { member: 1, admin: 8, owner: 15 } as const
export type Level = (typeof LEVELS)[keyof typeof LEVELS]

/** An environment. Its id is in the address of every page. */
export interface TeamSummary {
  id: number
  project_id: number
  name: string
  api_token: string
  timezone: string
  /** False until the first event arrived. */
  ingested_event: boolean
}

export interface ProjectSummary {
  id: number
  name: string
}

export interface OrganizationSummary {
  id: string
  name: string
  membership_level: Level | null
}

export interface Organization extends OrganizationSummary {
  enforce_2fa: boolean | null
  created_at: string
  /** Only what this user may see. */
  projects: ProjectSummary[]
  teams: TeamSummary[]
}

export interface Me {
  id: number
  uuid: string
  email: string
  first_name: string
  last_name: string
  has_password: boolean
  is_2fa_enabled: boolean
  /** The current one. Null for someone who has left every organisation. */
  organization: Organization | null
  organizations: OrganizationSummary[]
  /** The environment used last. */
  team: TeamSummary | null
}

export interface Preflight {
  /** False until the first account exists. */
  initiated: boolean
  /** Without it, invite and reset links have to be passed on by hand. */
  email_service_available: boolean
}

export const meQuery = queryOptions({
  queryKey: ['me'],
  queryFn: ({ signal }) => request<Me>('GET', '/api/users/@me/', { signal }),
  staleTime: 60_000,
})

export const preflightQuery = queryOptions({
  queryKey: ['preflight'],
  queryFn: ({ signal }) => request<Preflight>('GET', '/_preflight/', { signal }),
  staleTime: 60_000,
})

/** Fails with status 401 and code `2fa_required` when a second factor is needed. */
export const signIn = (body: { email: string; password: string }) => request<unknown>('POST', '/api/login/', { body })

/** `token` is a code from the app, or a backup code. */
export const verifySecondFactor = (token: string) =>
  request<unknown>('POST', '/api/login/token/', { body: { token } })

export const signOut = () => request<unknown>('POST', '/logout/')

/** Makes the first account, or an account on a server that is open for sign-up. */
export const signUp = (body: { first_name: string; email: string; password: string; organization_name: string }) =>
  request<unknown>('POST', '/api/signup/', { body })

export interface Invite {
  target_email: string
  organization_name: string
}

export const inviteQuery = (token: string) =>
  queryOptions({
    queryKey: ['invite', token],
    queryFn: ({ signal }) => request<Invite>('GET', `/api/signup/${encodeURIComponent(token)}/`, { signal }),
  })

/** Without a body for someone who is signed in and joins with that account. */
export const acceptInvite = (token: string, body: { first_name?: string; password?: string } = {}) =>
  request<unknown>('POST', `/api/signup/${encodeURIComponent(token)}/`, { body })

/** Answers the same whether or not the address has an account. */
export const requestReset = (email: string) => request<unknown>('POST', '/api/reset/', { body: { email } })

export const resetTokenQuery = (user: string, token: string) =>
  queryOptions({
    queryKey: ['reset', user, token],
    queryFn: ({ signal }) =>
      request<unknown>('GET', `/api/reset/${encodeURIComponent(user)}/`, { query: { token }, signal }).then(() => true),
  })

export const completeReset = (user: string, body: { token: string; password: string }) =>
  request<unknown>('POST', `/api/reset/${encodeURIComponent(user)}/`, { body })

/** The server remembers the last place, for the next sign-in and for plain links. */
export const setCurrentTeam = (id: number) =>
  request<Me>('PATCH', '/api/users/@me/', { body: { set_current_team: id } })

export const setCurrentOrganization = (id: string) =>
  request<Me>('PATCH', '/api/users/@me/', { body: { set_current_organization: id } })

export function displayName(user: { first_name: string; last_name?: string; email: string }): string {
  return `${user.first_name} ${user.last_name ?? ''}`.trim() || user.email
}
