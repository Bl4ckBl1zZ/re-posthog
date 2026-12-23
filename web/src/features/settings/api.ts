import { queryOptions } from '@tanstack/react-query'

import { environmentPath, type Page, request } from '@/api/request'
import type { Level, Me, Organization, ProjectSummary } from '@/features/auth/api'

// Shapes of the accounts lane, by hand until its generated types are merged. See web/README.md.

// --- Project -------------------------------------------------------------------------

/** The environment whose id is in the address. It has the token and all data settings. */
export interface EnvironmentSettings {
  id: number
  name: string
  api_token: string
  timezone: string
  /** 0 is Sunday, 1 is Monday. */
  week_start_day: number
  anonymize_ips: boolean
  /** Addresses where the toolbar and similar tools may run. */
  app_urls: string[]
}

export const environmentQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['environment', teamId],
    queryFn: ({ signal }) => request<EnvironmentSettings>('GET', environmentPath(teamId), { signal }),
  })

export const updateEnvironment = (teamId: number, body: Partial<Omit<EnvironmentSettings, 'id' | 'api_token'>>) =>
  request<EnvironmentSettings>('PATCH', environmentPath(teamId), { body })

/** The old token stops working at once. */
export const resetToken = (teamId: number) =>
  request<EnvironmentSettings>('PATCH', environmentPath(teamId, 'reset_token/'))

/** The new project has one environment. */
export const createProject = (organizationId: string, name: string) =>
  request<ProjectSummary>('POST', `/api/organizations/${organizationId}/projects/`, { body: { name } })

/** Takes the id of the project, which can differ from that of the environment. */
export const updateProject = (projectId: number, body: { name: string }) =>
  request<ProjectSummary>('PATCH', `/api/projects/${projectId}/`, { body })

export const deleteProject = (projectId: number) => request<undefined>('DELETE', `/api/projects/${projectId}/`)

// --- Keys ----------------------------------------------------------------------------

export interface ApiKey {
  id: string
  label: string
  mask_value: string
  /** `*` is everything. */
  scopes: string[]
  created_at: string
  last_used_at?: string | null
  /** Only in the answer that creates the key. It is never shown again. */
  value?: string | null
}

export const listPersonalKeys = (signal: AbortSignal) =>
  request<ApiKey[]>('GET', '/api/personal_api_keys/', { signal })

export const createPersonalKey = (body: { label: string; scopes: string[] }) =>
  request<ApiKey>('POST', '/api/personal_api_keys/', { body })

export const deletePersonalKey = (id: string) => request<undefined>('DELETE', `/api/personal_api_keys/${id}/`)

/** Keys of the project for server SDKs. Admins only. */
export const listServerKeys = (teamId: number, signal: AbortSignal) =>
  request<ApiKey[]>('GET', environmentPath(teamId, 'project_secret_api_keys/'), { signal })

export const createServerKey = (teamId: number, body: { label: string; scopes: string[] }) =>
  request<ApiKey>('POST', environmentPath(teamId, 'project_secret_api_keys/'), { body })

export const deleteServerKey = (teamId: number, id: string) =>
  request<undefined>('DELETE', environmentPath(teamId, `project_secret_api_keys/${id}/`))

// --- Organisation --------------------------------------------------------------------

export const updateOrganization = (id: string, body: { name?: string; enforce_2fa?: boolean }) =>
  request<Organization>('PATCH', `/api/organizations/${id}/`, { body })

export const deleteOrganization = (id: string) => request<undefined>('DELETE', `/api/organizations/${id}/`)

export interface Member {
  id: string
  level: Level
  joined_at: string
  is_2fa_enabled: boolean
  user: { uuid: string; name: string; email: string }
}

export interface PendingInvite {
  id: string
  target_email: string
  level: Level
  created_at: string
  expires_at: string
  is_expired: boolean
}

export interface NewInvite extends PendingInvite {
  /** A mail server has accepted the e-mail. */
  emailing_attempt_made: boolean
  /** Only if no e-mail was meant to go out, and only in this answer. */
  invite_link?: string | null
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

export interface ResetOptions {
  /** For someone who has lost their phone and the backup codes. */
  remove_second_factor: boolean
  /** For an account that someone else may have used. */
  remove_api_keys: boolean
}

/** For someone who cannot sign in. `link` is null if it was sent by e-mail. */
export const resetMemberPassword = (organizationId: string, userUuid: string, options: ResetOptions) =>
  request<{ link?: string | null }>('POST', `/api/organizations/${organizationId}/members/${userUuid}/password_reset/`, {
    body: options,
  })

export const invitesQuery = (organizationId: string) =>
  queryOptions({
    queryKey: ['invites', organizationId],
    queryFn: ({ signal }) =>
      request<Page<PendingInvite>>('GET', `/api/organizations/${organizationId}/invites/`, {
        query: PEOPLE,
        signal,
      }).then((page) => page.results),
  })

export const createInvite = (organizationId: string, body: { target_email: string; level: Level; send_email: boolean }) =>
  request<NewInvite>('POST', `/api/organizations/${organizationId}/invites/`, { body })

export const deleteInvite = (organizationId: string, id: string) =>
  request<undefined>('DELETE', `/api/organizations/${organizationId}/invites/${id}/`)

// --- Account -------------------------------------------------------------------------

export const updateMe = (body: {
  name?: string
  current_password?: string
  password?: string
}) => request<Me>('PATCH', '/api/users/@me/', { body })

export interface LoginSession {
  id: string
  created_at: string
  last_seen_at: string
  user_agent: string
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

/** These ask for the password again, so an open browser is not enough to take over an account. */
type Confirmed = { current_password: string }

/** Makes a new secret. It counts only after `confirmTwoFactor`. */
export const startTwoFactor = (body: Confirmed) =>
  request<{ secret: string; otpauth_url: string }>('POST', '/api/users/@me/two_factor_start_setup/', { body })
/** Turns it on, and ends all other sessions. */
export const confirmTwoFactor = (token: string) =>
  request<{ backup_codes: string[] }>('POST', '/api/users/@me/two_factor_validate/', { body: { token } })
export const disableTwoFactor = (body: Confirmed) =>
  request<unknown>('POST', '/api/users/@me/two_factor_disable/', { body })
/** Old codes stop working. */
export const createBackupCodes = (body: Confirmed) =>
  request<{ backup_codes: string[] }>('POST', '/api/users/@me/two_factor_backup_codes/', { body })
