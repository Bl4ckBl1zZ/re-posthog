import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { Level, Me, Organization, ProjectSummary } from '@/features/auth/api'

// Shapes assumed from PostHog's API. See "Assumed API" in web/README.md.

// --- Project -------------------------------------------------------------------------

/** Settings of the environment whose id is in the address, under the name of its project. */
export interface ProjectSettings {
  id: number
  name: string
  api_token: string
  timezone: string
  /** 0 is Sunday, 1 is Monday. */
  week_start_day: 0 | 1
  anonymize_ips: boolean
  /** Addresses where the toolbar and similar tools may run. */
  app_urls: string[]
}

export const projectQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['project', teamId],
    queryFn: ({ signal }) => request<ProjectSettings>('GET', projectPath(teamId), { signal }),
  })

export const updateProject = (teamId: number, body: Partial<Omit<ProjectSettings, 'id' | 'api_token'>>) =>
  request<ProjectSettings>('PATCH', projectPath(teamId), { body })

/** The new project has one environment with the same id. */
export const createProject = (organizationId: string, name: string) =>
  request<ProjectSummary>('POST', `/api/organizations/${organizationId}/projects/`, { body: { name } })

export const deleteProject = (teamId: number) => request<undefined>('DELETE', projectPath(teamId))

/** The old token stops working at once. */
export const resetToken = (teamId: number) =>
  request<ProjectSettings>('PATCH', projectPath(teamId, 'reset_token/'), { body: {} })

// --- Keys ----------------------------------------------------------------------------

export interface ApiKey {
  id: string
  label: string
  mask_value: string
  /** `*` is everything. */
  scopes: string[]
  created_at: string
  last_used_at: string | null
  /** Only in the answer that creates the key. It is never shown again. */
  value?: string
}

export const listPersonalKeys = (signal: AbortSignal) =>
  request<ApiKey[]>('GET', '/api/personal_api_keys/', { signal })

export const createPersonalKey = (body: { label: string; scopes: string[] }) =>
  request<ApiKey>('POST', '/api/personal_api_keys/', { body })

export const deletePersonalKey = (id: string) => request<undefined>('DELETE', `/api/personal_api_keys/${id}/`)

/** Keys of the project for server SDKs. Admins only. */
export const listServerKeys = (teamId: number, signal: AbortSignal) =>
  request<Page<ApiKey>>('GET', projectPath(teamId, 'project_secret_api_keys/'), { signal }).then(
    (page) => page.results,
  )

export const createServerKey = (teamId: number, body: { label: string; scopes: string[] }) =>
  request<ApiKey>('POST', projectPath(teamId, 'project_secret_api_keys/'), { body })

export const deleteServerKey = (teamId: number, id: string) =>
  request<undefined>('DELETE', projectPath(teamId, `project_secret_api_keys/${id}/`))

// --- Organisation --------------------------------------------------------------------

export const updateOrganization = (id: string, body: { name?: string; enforce_2fa?: boolean }) =>
  request<Organization>('PATCH', `/api/organizations/${id}/`, { body })

export const deleteOrganization = (id: string) => request<undefined>('DELETE', `/api/organizations/${id}/`)

export interface Member {
  id: string
  level: Level
  joined_at: string
  is_2fa_enabled: boolean
  last_login: string | null
  user: { uuid: string; first_name: string; last_name: string; email: string }
}

export interface PendingInvite {
  id: string
  target_email: string
  level: Level
  created_at: string
  is_expired: boolean
  /**
   * The secret part of the link, only in the answer that creates the invite. The server
   * keeps a hash. This differs from PostHog, where the id is the secret.
   */
  token?: string
  /** True if the server has sent the link by e-mail. */
  emailing_attempt_made: boolean
}

const PEOPLE = { limit: 500 }

export const membersQuery = (organizationId: string) =>
  queryOptions({
    queryKey: ['members', organizationId],
    queryFn: ({ signal }) =>
      request<Page<Member>>('GET', `/api/organizations/${organizationId}/members/`, { query: PEOPLE, signal }).then(
        (page) => page.results,
      ),
  })

export const updateMember = (organizationId: string, userUuid: string, level: Level) =>
  request<Member>('PATCH', `/api/organizations/${organizationId}/members/${userUuid}/`, { body: { level } })

/** Also how someone leaves an organisation. */
export const removeMember = (organizationId: string, userUuid: string) =>
  request<undefined>('DELETE', `/api/organizations/${organizationId}/members/${userUuid}/`)

export const invitesQuery = (organizationId: string) =>
  queryOptions({
    queryKey: ['invites', organizationId],
    queryFn: ({ signal }) =>
      request<Page<PendingInvite>>('GET', `/api/organizations/${organizationId}/invites/`, {
        query: PEOPLE,
        signal,
      }).then((page) => page.results),
  })

export const createInvite = (organizationId: string, body: { target_email: string; level: Level }) =>
  request<PendingInvite>('POST', `/api/organizations/${organizationId}/invites/`, { body })

export const deleteInvite = (organizationId: string, id: string) =>
  request<undefined>('DELETE', `/api/organizations/${organizationId}/invites/${id}/`)

// --- Account -------------------------------------------------------------------------

export const updateMe = (body: {
  first_name?: string
  last_name?: string
  current_password?: string
  password?: string
}) => request<Me>('PATCH', '/api/users/@me/', { body })

export interface LoginSession {
  id: string
  created_at: string
  last_activity: string
  /** Such as `Chrome 135 on macOS`. */
  device: string
  is_current: boolean
}

export const sessionsQuery = queryOptions({
  queryKey: ['login-sessions'],
  queryFn: ({ signal }) => request<LoginSession[]>('GET', '/api/users/@me/login_sessions/', { signal }),
})

export const endSession = (id: string) => request<undefined>('DELETE', `/api/users/@me/login_sessions/${id}/`)
export const endOtherSessions = () => request<unknown>('POST', '/api/users/@me/login_sessions/revoke_others/')

export interface TwoFactorStatus {
  is_enabled: boolean
  backup_codes_remaining: number
}

export const twoFactorQuery = queryOptions({
  queryKey: ['two-factor'],
  queryFn: ({ signal }) => request<TwoFactorStatus>('GET', '/api/users/@me/two_factor_status/', { signal }),
})

/** Makes a new secret. It counts only after `confirmTwoFactor`. */
export const startTwoFactor = () => request<{ secret: string }>('GET', '/api/users/@me/two_factor_start_setup/')
export const confirmTwoFactor = (token: string) =>
  request<unknown>('POST', '/api/users/@me/two_factor_validate/', { body: { token } })
export const disableTwoFactor = () => request<unknown>('POST', '/api/users/@me/two_factor_disable/')
/** Old codes stop working. */
export const createBackupCodes = () =>
  request<{ backup_codes: string[] }>('POST', '/api/users/@me/two_factor_backup_codes/')
