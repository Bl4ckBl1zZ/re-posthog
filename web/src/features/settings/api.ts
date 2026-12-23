import { infiniteQueryOptions, queryOptions } from '@tanstack/react-query'

import { api, unwrap } from '@/api/client'
import type { components } from '@/api/schema'
import type { PropertyFilter } from '@/components/property-filter'
import type { Level, Me, Organization, ProjectSummary } from '@/features/auth/api'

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
export const updateProject = (project: number, body: { name: string }): Promise<ProjectSummary> =>
  unwrap(api.PATCH('/api/projects/{project}/', { params: { path: { project: String(project) } }, body }))

export const deleteProject = (project: number) =>
  unwrap(api.DELETE('/api/projects/{project}/', { params: { path: { project: String(project) } } }))

// --- Keys ----------------------------------------------------------------------------

/** `value` is only in the answer that creates the key. It is never shown again. The scope `*` is everything. */
export type ApiKey = Schemas['SecretKey']

export const listPersonalKeys = (signal: AbortSignal): Promise<ApiKey[]> =>
  unwrap(api.GET('/api/personal_api_keys/', { signal }))

export const createPersonalKey = (body: { label: string; scopes: string[] }): Promise<ApiKey> =>
  unwrap(api.POST('/api/personal_api_keys/', { body }))

export const deletePersonalKey = (id: string) =>
  unwrap(api.DELETE('/api/personal_api_keys/{id}/', { params: { path: { id } } }))

/** Keys of the project for server SDKs. Admins only. */
export const listServerKeys = (teamId: number, signal: AbortSignal) =>
  unwrap(
    api.GET('/api/environments/{environment}/project_secret_api_keys/', { params: environmentOf(teamId), signal }),
  )

export const createServerKey = (teamId: number, body: { label: string; scopes: string[] }) =>
  unwrap(api.POST('/api/environments/{environment}/project_secret_api_keys/', { params: environmentOf(teamId), body }))

export const deleteServerKey = (teamId: number, key: string) =>
  unwrap(
    api.DELETE('/api/environments/{environment}/project_secret_api_keys/{key}/', {
      params: { path: { environment: String(teamId), key } },
    }),
  )

// --- Organisation --------------------------------------------------------------------

export const updateOrganization = (id: string, body: Schemas['UpdateOrganization']): Promise<Organization> =>
  unwrap(api.PATCH('/api/organizations/{organization}/', { params: organizationOf(id), body }))

export const deleteOrganization = (id: string) =>
  unwrap(api.DELETE('/api/organizations/{organization}/', { params: organizationOf(id) }))

export type Member = Schemas['Member']
export type PendingInvite = Schemas['Invite']
/** `invite_link` is there only if no e-mail was meant to go out, and only in this answer. */
export type NewInvite = Schemas['NewInvite']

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

/** `detail` has ids and the names of fields, never values. */
export type Activity = Omit<Schemas['Activity'], 'detail'> & { detail: Record<string, unknown> }

const ACTIVITY_PAGE = 50

/** Newest first. Admins only. */
export const activityQuery = (organizationId: string, scope: string | null) =>
  infiniteQueryOptions({
    queryKey: ['activity', organizationId, scope],
    queryFn: async ({ pageParam, signal }) => {
      const query = { limit: ACTIVITY_PAGE, ...(scope !== null && { scope }), ...(pageParam !== null && { before: pageParam }) }
      const params = { ...organizationOf(organizationId), query }
      const list = await unwrap(api.GET('/api/organizations/{organization}/activity_log/', { params, signal }))
      return list.results as unknown as Activity[]
    },
    initialPageParam: null as number | null,
    getNextPageParam: (last) => (last.length < ACTIVITY_PAGE ? null : (last.at(-1)?.id ?? null)),
  })

export const createInvite = (organizationId: string, body: Schemas['CreateInvite']) =>
  unwrap(api.POST('/api/organizations/{organization}/invites/', { params: organizationOf(organizationId), body }))

export const deleteInvite = (organization: string, invite: string) =>
  unwrap(api.DELETE('/api/organizations/{organization}/invites/{invite}/', { params: { path: { organization, invite } } }))

// --- Account -------------------------------------------------------------------------

export const updateMe = (body: Schemas['UpdateUser']): Promise<Me> =>
  unwrap(api.PATCH('/api/users/{user}/', { params: ME, body }))

export type LoginSession = Pick<Schemas['Session'], 'id' | 'created_at' | 'last_seen_at' | 'user_agent' | 'is_current'>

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
