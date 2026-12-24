import { queryOptions } from '@tanstack/react-query'

import { api, unwrap } from '@/api/client'
import { environmentPath, projectPath, request, send } from '@/api/request'
import type { components } from '@/api/schema'
import { parseCsv } from '@/charts/core/csv'
import type { PropertyFilter } from '@/components/property-filter'
import type { Level, Me, MemberNotice, Organization, ProjectSummary } from '@/features/auth/api'

import type { FilterNode } from './event-filter'

type Schemas = components['schemas']

const environmentOf = (teamId: number) => ({ path: { environment: String(teamId) } })
const organizationOf = (organization: string) => ({ path: { organization } })
const memberOf = (organization: string, user: string) => ({ path: { organization, user } })
const ME = { path: { user: '@me' } }

// --- Project -------------------------------------------------------------------------

/** Replaces a part of a path, such as an id, so that charts show one page. */
export interface PathCleaning {
  regex: string
  alias?: string
  order?: number
}

/** The parts that the document only calls objects. */
interface Shapes {
  test_account_filters: PropertyFilter[]
  path_cleaning_filters: PathCleaning[]
  /** All settings that are no field of their own, with PostHog's names. */
  settings: Record<string, unknown>
}

/** The environment whose id is in the address. It has the token and all data settings. */
export type EnvironmentSettings = Pick<
  Schemas['Environment'],
  | 'id'
  | 'name'
  | 'api_token'
  | 'timezone'
  | 'week_start_day'
  | 'anonymize_ips'
  | 'cookieless_enabled'
  | 'app_urls'
  | 'ingested_event'
  | 'drop_events_older_than_seconds'
  | 'event_retention_days'
  | 'session_recording_opt_in'
  | 'replay_retention_days'
  | 'person_properties_current'
  | 'person_processing_opt_out'
> &
  Shapes

/** `settings` are merged: a null removes one. */
export type EnvironmentChange = Omit<Schemas['UpdateEnvironment'], keyof Shapes> & Partial<Shapes>

const toSettings = (environment: Schemas['Environment']) => environment as unknown as EnvironmentSettings

/** `ingested_event` is false until the first event arrived. */
export const environmentQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['environment', teamId],
    queryFn: async ({ signal }) =>
      toSettings(await unwrap(api.GET('/api/environments/{environment}/', { params: environmentOf(teamId), signal }))),
  })

export const updateEnvironment = async (teamId: number, change: EnvironmentChange) => {
  const body = change as unknown as Schemas['UpdateEnvironment']
  return toSettings(await unwrap(api.PATCH('/api/environments/{environment}/', { params: environmentOf(teamId), body })))
}

/** The old token stops working at once. */
export const resetToken = async (teamId: number) =>
  toSettings(await unwrap(api.PATCH('/api/environments/{environment}/reset_token/', { params: environmentOf(teamId) })))

/** The new project has one environment. */
export const createProject = (organizationId: string, name: string): Promise<ProjectSummary> =>
  unwrap(
    api.POST('/api/organizations/{organization}/projects/', { params: organizationOf(organizationId), body: { name } }),
  )

/** Needs an administrator of the project. */
export const createEnvironment = (project: number, name: string) =>
  unwrap(api.POST('/api/projects/{project}/environments/', { params: { path: { project: String(project) } }, body: { name } }))

/** Not possible for the first one of a project. */
export const deleteEnvironment = (teamId: number) =>
  unwrap(api.DELETE('/api/environments/{environment}/', { params: environmentOf(teamId) }))

/** Takes the id of the project, which can differ from that of the environment. */
export const updateProject = (project: number, body: { name?: string; tags?: string[] }) =>
  request<ProjectSummary>('PATCH', `/api/projects/${project}/`, { body })

/** With all its data. Needs an administrator of both organisations. */
export const moveProject = (project: number, organizationId: string) =>
  request<ProjectSummary>('POST', `/api/projects/${project}/move/`, { body: { organization_id: organizationId } })

/** Turns the filter for internal and test users on or off for every insight that has one. */
export const applyTestAccountFilter = (teamId: number, enabled: boolean) =>
  request<{ changed: number }>('POST', environmentPath(teamId, 'apply_test_account_filter/'), { body: { enabled } })

/** What a filter would have dropped of the events that arrived in the last 24 hours. Changes nothing. */
export interface FilterTrial {
  total: number
  dropped: number
  /** The names with the most of them. */
  events: { event: string; total: number; dropped: number }[]
}

export const tryEventFilter = (teamId: number, filter: FilterNode, signal?: AbortSignal) =>
  request<FilterTrial>('POST', projectPath(teamId, 'event_filter/try/'), { body: { filter }, ...(signal && { signal }) })

/** How many events were dropped by a filter, for each of the last days in UTC. */
export const droppedQuery = (teamId: number, days: number) =>
  queryOptions({
    queryKey: ['ingestion-warnings', teamId, 'event_filter', days],
    queryFn: async ({ signal }) => {
      const { results } = await request<{ results: { type: string; count: number; per_day: number[] }[] }>(
        'GET',
        projectPath(teamId, 'ingestion_warnings/'),
        { query: { days }, signal },
      )
      return results.find(({ type }) => type === 'event_filter') ?? { count: 0, per_day: Array.from({ length: days }, () => 0) }
    },
  })

export const deleteProject = (project: number) =>
  unwrap(api.DELETE('/api/projects/{project}/', { params: { path: { project: String(project) } } }))

// --- Pictures ------------------------------------------------------------------------

/** Of the person who is signed in, of an organisation or of a project. */
export type PictureOf = { kind: 'user' } | { kind: 'organization'; id: string } | { kind: 'project'; id: number }

const picturePath = (of: PictureOf) =>
  of.kind === 'user' ? '/api/users/@me/picture/' : `/api/${of.kind}s/${of.id}/picture/`

/** `data` is a small PNG, JPEG or WebP in base64. */
export const savePicture = (of: PictureOf, data: string) =>
  request<{ picture: number }>('PUT', picturePath(of), { body: { data } })
export const deletePicture = (of: PictureOf) => request<void>('DELETE', picturePath(of))

// --- Keys ----------------------------------------------------------------------------

/** `value` is only in the answer that creates or renews the key. It is never shown again. The scope `*` is everything. */
export interface ApiKey {
  id: string
  label: string
  value?: string | null
  mask_value: string
  scopes: string[]
  created_at: string
  last_used_at?: string | null
  expires_at?: string | null
  /** The next two are only there for keys of a project. Null: made before this was kept, or by somebody who has left. */
  created_by?: { uuid: string; name: string; email: string; picture: string | null } | null
  last_rolled_at?: string | null
  /** The rest is only there for personal keys. */
  description?: string
  /** Environments. Null: all that the person can open. */
  scoped_teams?: number[] | null
  scoped_organizations?: string[] | null
}

/** A limit that is null is taken away, and so is an expiry. */
export interface KeyValues {
  label: string
  scopes: string[]
  description?: string
  expires_at?: string | null
  scoped_teams?: number[] | null
  scoped_organizations?: string[] | null
}

const PERSONAL_KEYS = '/api/personal_api_keys/'

export const listPersonalKeys = (signal: AbortSignal) => request<ApiKey[]>('GET', PERSONAL_KEYS, { signal })
export const createPersonalKey = (body: KeyValues) => request<ApiKey>('POST', PERSONAL_KEYS, { body })
export const updatePersonalKey = (id: string, body: Partial<KeyValues>) =>
  request<ApiKey>('PATCH', `${PERSONAL_KEYS}${id}/`, { body })
/** The old value stops working at once. Without `expires_at` it stays as it is. */
export const rollPersonalKey = async (id: string, expires_at?: string | null) => {
  // An expired key cannot be renewed with its old date, so that comes first.
  if (expires_at !== undefined) await updatePersonalKey(id, { expires_at })
  return request<ApiKey>('POST', `${PERSONAL_KEYS}${id}/roll/`)
}
export const deletePersonalKey = (id: string) => request<void>('DELETE', `${PERSONAL_KEYS}${id}/`)

/** Keys of the project for server SDKs. Admins only. */
const serverKeys = (teamId: number, rest = '') => environmentPath(teamId, `project_secret_api_keys/${rest}`)

export const listServerKeys = (teamId: number, signal: AbortSignal) => request<ApiKey[]>('GET', serverKeys(teamId), { signal })
export const createServerKey = (teamId: number, body: KeyValues) => request<ApiKey>('POST', serverKeys(teamId), { body })
export const updateServerKey = (teamId: number, id: string, body: Partial<KeyValues>) =>
  request<ApiKey>('PATCH', serverKeys(teamId, `${id}/`), { body })
export const rollServerKey = async (teamId: number, id: string, expires_at?: string | null) => {
  // As for personal keys: a new value does not change when the key ends.
  if (expires_at !== undefined) await updateServerKey(teamId, id, { expires_at })
  return request<ApiKey>('POST', serverKeys(teamId, `${id}/roll/`))
}
export const deleteServerKey = (teamId: number, id: string) => request<void>('DELETE', serverKeys(teamId, `${id}/`))

// --- Organisation --------------------------------------------------------------------

export type OrganizationChange = Schemas['UpdateOrganization'] & { member_notice?: MemberNotice | null }

export const updateOrganization = (id: string, body: OrganizationChange) =>
  request<Organization>('PATCH', `/api/organizations/${id}/`, { body })

export const deleteOrganization = (id: string) =>
  unwrap(api.DELETE('/api/organizations/{organization}/', { params: organizationOf(id) }))

export interface MemberUser {
  uuid: string
  name: string
  email: string
  /** Counts up with each new picture. Null without one. */
  picture?: number | null
}

export type Member = Omit<Schemas['Member'], 'user'> & {
  user: MemberUser
  /** Null if they have not signed in since the server keeps it. */
  last_login_at?: string | null
  is_email_verified?: boolean
}

/** A project that somebody can open as soon as they join. */
export interface InviteProject {
  id: number
  is_admin?: boolean
}

export type PendingInvite = Omit<Schemas['Invite'], 'created_by'> & {
  created_by?: MemberUser | null
  /** Null if it went out by mail: who has that link has shown that the address is theirs. */
  invite_link?: string | null
}
export type NewInvite = PendingInvite & { emailing_attempt_made: boolean }

const PEOPLE = { limit: 500 }

/** Who was added to a private project. Admins of the organisation can see it anyway. */
export const projectMembersQuery = (projectId: number) =>
  queryOptions({
    queryKey: ['project-members', projectId],
    queryFn: async ({ signal }) => {
      const params = { path: { project: String(projectId) } }
      return (await unwrap(api.GET('/api/projects/{project}/members/', { params, signal }))).results
    },
  })

/** The file of the activity log, taken apart. The first row has the titles. */
export const fetchActivityRows = async (address: string): Promise<string[][]> => parseCsv(await (await send('GET', address)).text())

export const membersQuery = (organizationId: string) =>
  queryOptions({
    queryKey: ['members', organizationId],
    queryFn: async ({ signal }): Promise<Member[]> => {
      const params = { ...organizationOf(organizationId), query: PEOPLE }
      return (await unwrap(api.GET('/api/organizations/{organization}/members/', { params, signal }))).results
    },
  })

export const updateMember = (organizationId: string, userUuid: string, level: Level) =>
  unwrap(
    api.PATCH('/api/organizations/{organization}/members/{user}/', {
      params: memberOf(organizationId, userUuid),
      body: { level },
    }),
  )

/** Also how someone leaves an organisation. */
export const removeMember = (organizationId: string, userUuid: string) =>
  unwrap(
    api.DELETE('/api/organizations/{organization}/members/{user}/', { params: memberOf(organizationId, userUuid) }),
  )

/**
 * `remove_second_factor` is for someone who has lost their phone and the backup codes, and
 * `remove_api_keys` for an account that someone else may have used.
 */
export type ResetOptions = Required<Schemas['ResetOptions']>

/** For someone who cannot sign in. `link` is null if it was sent by e-mail. */
export const resetMemberPassword = (organizationId: string, userUuid: string, options: ResetOptions) =>
  unwrap(
    api.POST('/api/organizations/{organization}/members/{user}/password_reset/', {
      params: memberOf(organizationId, userUuid),
      body: options,
    }),
  )

export const invitesQuery = (organizationId: string) =>
  queryOptions({
    queryKey: ['invites', organizationId],
    queryFn: async ({ signal }): Promise<PendingInvite[]> => {
      const params = { ...organizationOf(organizationId), query: PEOPLE }
      return (await unwrap(api.GET('/api/organizations/{organization}/invites/', { params, signal }))).results
    },
  })

export interface Invitee {
  target_email: string
  name: string
  level: Level
  projects: InviteProject[]
}

/** At most 20. If one is refused none is made, and the error has `invites.<index>.<field>`. */
export const createInvites = (organizationId: string, body: { invites: Invitee[]; message: string; send_email: boolean }) =>
  request<NewInvite[]>('POST', `/api/organizations/${organizationId}/invites/bulk/`, { body })

/** Makes a new link that is good for three days again. The old one stops working. */
export const resendInvite = (organizationId: string, invite: string) =>
  request<NewInvite>('POST', `/api/organizations/${organizationId}/invites/${invite}/resend/`)

/** Who is listed in which project. Administrators of the organisation can open all. */
export const projectAccessQuery = (organizationId: string) =>
  queryOptions({
    queryKey: ['project-access', organizationId],
    queryFn: async ({ signal }) =>
      (
        await request<{ results: { project_id: number; user: string; is_admin: boolean }[] }>(
          'GET',
          `/api/organizations/${organizationId}/project_members/`,
          { signal },
        )
      ).results,
  })

export interface Belonging {
  team_id: number
  project_name: string
  scope: 'Insight' | 'Dashboard' | 'Replay' | 'Subscription'
  item_id: string
  name: string
  created_at: string
}
export interface Belongings {
  shared: Belonging[]
  subscriptions: Belonging[]
  api_keys: { label: string; mask_value: string; last_used_at?: string | null }[]
}

/** What to know before somebody leaves. */
export const belongingsQuery = (organizationId: string, userUuid: string) =>
  queryOptions({
    queryKey: ['belongings', organizationId, userUuid],
    queryFn: ({ signal }) =>
      request<Belongings>('GET', `/api/organizations/${organizationId}/members/${userUuid}/belongings/`, { signal }),
    staleTime: 0,
  })

/** Lets a member open a private project, or makes them an administrator of one. */
export const setProjectMember = (project: number, userUuid: string, is_admin: boolean) =>
  request<void>('PUT', `/api/projects/${project}/members/${userUuid}/`, { body: { is_admin } })
export const removeProjectMember = (project: number, userUuid: string) =>
  request<void>('DELETE', `/api/projects/${project}/members/${userUuid}/`)

export const deleteInvite = (organization: string, invite: string) =>
  unwrap(api.DELETE('/api/organizations/{organization}/invites/{invite}/', { params: { path: { organization, invite } } }))

// --- Account -------------------------------------------------------------------------

export const updateMe = (body: Schemas['UpdateUser']): Promise<Me> =>
  unwrap(api.PATCH('/api/users/{user}/', { params: ME, body }))

export type LoginSession = Pick<Schemas['Session'], 'id' | 'created_at' | 'last_seen_at' | 'user_agent' | 'is_current'> & {
  /** Such as `Berlin, Germany`. Null if it is not known. */
  place?: string | null
  /** `password`, `two_factor`, `invite` or `signup`. */
  method?: string | null
}

export const sessionsQuery = queryOptions({
  queryKey: ['login-sessions'],
  queryFn: ({ signal }): Promise<LoginSession[]> =>
    unwrap(api.GET('/api/users/{user}/login_sessions/', { params: ME, signal })),
})

export const endSession = (session: string) =>
  unwrap(api.DELETE('/api/users/{user}/login_sessions/{session}/', { params: { path: { user: '@me', session } } }))
export const endOtherSessions = () =>
  unwrap(api.POST('/api/users/{user}/login_sessions/revoke_others/', { params: ME }))

export const twoFactorQuery = queryOptions({
  queryKey: ['two-factor'],
  queryFn: ({ signal }) => unwrap(api.GET('/api/users/{user}/two_factor_status/', { params: ME, signal })),
})

/** These ask for the password again, so an open browser is not enough to take over an account. */
type Confirmed = Schemas['ConfirmPassword']

/** Makes a new secret. It counts only after `confirmTwoFactor`. */
export const startTwoFactor = (body: Confirmed) =>
  unwrap(api.POST('/api/users/{user}/two_factor_start_setup/', { params: ME, body }))
/** Turns it on, and ends all other sessions. */
export const confirmTwoFactor = (token: string) =>
  unwrap(api.POST('/api/users/{user}/two_factor_validate/', { params: ME, body: { token } }))
export const disableTwoFactor = (body: Confirmed) =>
  unwrap(api.POST('/api/users/{user}/two_factor_disable/', { params: ME, body }))
/** Old codes stop working. */
export const createBackupCodes = (body: Confirmed) =>
  unwrap(api.POST('/api/users/{user}/two_factor_backup_codes/', { params: ME, body }))
