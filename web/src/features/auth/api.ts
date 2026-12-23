import { queryOptions } from '@tanstack/react-query'

import { request } from '@/api/request'

// Shapes of the accounts lane, by hand until its generated types are merged. See web/README.md.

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
  /** False until the first event arrived. Asked for: the server does not send it yet. */
  ingested_event?: boolean
}

export interface ProjectSummary {
  id: number
  name: string
  /** Admin for project admins as well, who may be plain members of the organisation. */
  effective_membership_level: Level
  environments: TeamSummary[]
}

export interface OrganizationSummary {
  id: string
  name: string
  membership_level: Level
}

export interface Organization extends OrganizationSummary {
  enforce_2fa: boolean
  created_at: string
  /** Only what this user may see. */
  projects: ProjectSummary[]
  teams: TeamSummary[]
}

export interface Me {
  id: number
  uuid: string
  email: string
  name: string
  /** False until the link in our mail was opened. Missing on older servers. */
  is_email_verified?: boolean
  has_password: boolean
  is_2fa_enabled: boolean
  /**
   * The one used last. Null without one, and also if it asks for a second factor that this
   * person does not have yet.
   */
  organization?: Organization | null
  organizations: OrganizationSummary[]
  /** The environment used last. */
  team?: TeamSummary | null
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
  // Another tab can have changed who is signed in, and where.
  refetchOnWindowFocus: 'always',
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

export const signOut = () => request<unknown>('POST', '/api/logout/')

/** Makes the first account, with an organisation and a project. */
export const signUp = (body: {
  name: string
  email: string
  password: string
  organization_name: string
  project_name: string
}) =>
  request<unknown>('POST', '/api/signup/', { body })

export interface Invite {
  target_email: string
  organization_name: string
  /** The invited person has to sign in first. */
  has_account: boolean
}

export const inviteQuery = (token: string) =>
  queryOptions({
    queryKey: ['invite', token],
    queryFn: ({ signal }) => request<Invite>('GET', `/api/signup/${encodeURIComponent(token)}/`, { signal }),
  })

/** Without a body for someone who is signed in and joins with that account. */
export const acceptInvite = (token: string, body: { name?: string; password?: string } = {}) =>
  request<unknown>('POST', `/api/signup/${encodeURIComponent(token)}/`, { body })

/** Answers the same whether or not the address has an account. */
export const requestReset = (email: string) => request<unknown>('POST', '/api/reset/', { body: { email } })

/** What a reset link will do. The lists are empty if the address was confirmed before. */
export interface ResetInfo {
  email: string
  needs_code: boolean
  is_email_verified: boolean
  api_keys: { label: string; mask_value: string; created_at: string; last_used_at?: string | null }[]
  organizations: { id: string; name: string; joined_at: string }[]
  /** An administrator has chosen these. */
  removes_second_factor: boolean
  removes_api_keys: boolean
}

export const checkReset = (token: string, signal?: AbortSignal) =>
  request<ResetInfo>('POST', '/api/reset/check/', { body: { token }, ...(signal && { signal }) })

export const resetInfoQuery = (token: string) =>
  queryOptions({
    queryKey: ['reset', token],
    queryFn: ({ signal }) => checkReset(token, signal),
    // The form must not change while someone fills it in.
    staleTime: Infinity,
    gcTime: 0,
  })

export interface ResetResult {
  removed_api_keys: number
  removed_second_factor: boolean
  left_organizations: number
}

/**
 * Fails with `2fa_required` or `2fa_invalid` for the code, and with `choice_required` as long as
 * nobody has said what happens to the keys of an account that was never confirmed.
 */
export const completeReset = (body: {
  token: string
  password: string
  code?: string
  remove_api_keys?: boolean
  leave_organizations: string[]
}) => request<ResetResult>('POST', '/api/reset/complete/', { body })

export const requestEmailVerification = () => request<unknown>('POST', '/api/users/@me/request_email_verification/')

/** Works only for the person whom the link was sent to. */
export const verifyEmail = (token: string) =>
  request<unknown>('POST', '/api/users/@me/verify_email/', { body: { token } })

/** The server remembers the last place, for the next sign-in and for plain links. */
export const setCurrentTeam = (id: number) =>
  request<Me>('PATCH', '/api/users/@me/', { body: { set_current_team: id } })

export const setCurrentOrganization = (id: string) =>
  request<Me>('PATCH', '/api/users/@me/', { body: { set_current_organization: id } })

export const displayName = (user: { name: string; email: string }) => user.name || user.email
