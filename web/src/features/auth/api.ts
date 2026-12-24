import { queryOptions } from '@tanstack/react-query'

import { api, unwrap } from '@/api/client'
import { request } from '@/api/request'
import type { components } from '@/api/schema'

// The parts of the server's types that the app uses, so tests do not have to make up the rest.
type Schemas = components['schemas']

/** Levels as in PostHog. */
export const LEVELS = { member: 1, admin: 8, owner: 15 } as const
export type Level = (typeof LEVELS)[keyof typeof LEVELS]

/** An environment. Its id is in the address of every page. */
export type TeamSummary = Pick<Schemas['EnvironmentBasic'], 'id' | 'project_id' | 'name' | 'api_token' | 'timezone' | 'test_account_filters_default_checked'>

/** The level is admin for project admins as well, who may be plain members of the organisation. */
export type ProjectSummary = Pick<Schemas['Project'], 'id' | 'name' | 'is_private' | 'effective_membership_level'> & {
  environments: TeamSummary[]
  /** Counts up with each new logo. Null without one. */
  picture?: number | null
  tags?: string[]
}

export type OrganizationSummary = Pick<Schemas['OrganizationBasic'], 'id' | 'name' | 'membership_level'>

/** Has only the projects that this user may see. */
export type Organization = OrganizationSummary &
  Pick<
    Schemas['Organization'],
    | 'enforce_2fa'
    | 'members_can_create_projects'
    | 'members_can_invite'
    | 'members_can_use_personal_api_keys'
    | 'members_can_see_org_members'
    | 'allow_publicly_shared_resources'
    | 'default_anonymize_ips'
    | 'allowed_domains'
    | 'created_at'
  > & {
    projects: ProjectSummary[]
    teams: TeamSummary[]
    /** Counts up with each new logo. Null without one. */
    picture?: number | null
    member_notice?: MemberNotice | null
    member_count?: number
  }

/** Stands above every page, for all members. */
export interface MemberNotice {
  message: string
  action: { label: string; url: string } | null
}

/** Which mails a person gets. What is not set has its default. */
export interface NotificationSettings {
  /** Somebody mentions them in a discussion. Default: yes. */
  mentions?: boolean
  /** Default: yes. */
  issue_assigned?: boolean
  /** A destination or batch export fails. Default: only those that they have made. */
  pipeline_failed?: boolean
  /** So many failures in a row before a mail. Default 5. */
  pipeline_failures?: number
  /** Default: no. */
  weekly_digest?: boolean
  weekly_errors?: boolean
  weekly_web?: boolean
  /** Environments without weekly mails. */
  muted_teams?: number[]
  /** Organisations where they do not want to hear of new members. */
  member_joined_off?: string[]
}

export type Me = Pick<
  Schemas['User'],
  'id' | 'uuid' | 'email' | 'name' | 'is_email_verified' | 'has_password' | 'is_2fa_enabled'
> & {
  /**
   * The one used last. Null without one, and also if it asks for a second factor that this
   * person does not have yet.
   */
  organization?: Organization | null
  /** Why `organization` is null, if a setting of it keeps this person out. */
  organization_refusal?: string | null
  organizations: OrganizationSummary[]
  /** Runs the whole installation. */
  is_staff?: boolean
  can_create_organizations?: boolean
  /** Becomes the address when the link that was sent there is opened. */
  pending_email?: string | null
  /** What this app keeps for the person. */
  settings?: { theme?: string; notifications?: NotificationSettings }
  /** Counts up with each new picture. Null without one. */
  picture?: number | null
  /** The environment used last. */
  team?: TeamSummary | null
}

/** `initiated` is false until the first account exists. Without mail, links have to be passed on by hand. */
export type Preflight = Pick<Schemas['Preflight'], 'initiated' | 'email_service_available'>

const ME = { path: { user: '@me' } }

export const meQuery = queryOptions({
  queryKey: ['me'],
  queryFn: ({ signal }): Promise<Me> => unwrap(api.GET('/api/users/{user}/', { params: ME, signal })),
  staleTime: 60_000,
  // Another tab can have changed who is signed in, and where.
  refetchOnWindowFocus: 'always',
})

export const preflightQuery = queryOptions({
  queryKey: ['preflight'],
  queryFn: ({ signal }): Promise<Preflight> => unwrap(api.GET('/_preflight/', { signal })),
  staleTime: 60_000,
})

/** Fails with status 401 and code `2fa_required` when a second factor is needed. */
export const signIn = (body: Schemas['Login']) => unwrap(api.POST('/api/login/', { body }))

/** `token` is a code from the app, or a backup code. */
export const verifySecondFactor = (token: string) =>
  unwrap(api.POST('/api/login/token/', { body: { token } }))

export const signOut = () => unwrap(api.POST('/api/logout/'))

/** Makes the first account, with an organisation and a project. */
export const signUp = (body: Schemas['SignUp']) => unwrap(api.POST('/api/signup/', { body }))

/** With `has_account`, the invited person has to sign in first. */
export type Invite = Schemas['InviteInfo']

export const inviteQuery = (token: string) =>
  queryOptions({
    queryKey: ['invite', token],
    queryFn: ({ signal }) => unwrap(api.GET('/api/signup/{token}/', { params: { path: { token } }, signal })),
  })

/** Without a body for someone who is signed in and joins with that account. */
export const acceptInvite = (token: string, body: Schemas['AcceptInvite'] = {}) =>
  unwrap(api.POST('/api/signup/{token}/', { params: { path: { token } }, body }))

/** Answers the same whether or not the address has an account. */
export const requestReset = (email: string) => unwrap(api.POST('/api/reset/', { body: { email } }))

/** What a reset link will do. The lists are empty if the address was confirmed before. */
export type ResetInfo = Schemas['ResetInfo']

export const checkReset = (token: string, signal?: AbortSignal) =>
  unwrap(api.POST('/api/reset/check/', { body: { token }, ...(signal && { signal }) }))

export const resetInfoQuery = (token: string) =>
  queryOptions({
    queryKey: ['reset', token],
    queryFn: ({ signal }) => checkReset(token, signal),
    // The form must not change while someone fills it in.
    staleTime: Infinity,
    gcTime: 0,
  })

export type ResetResult = Schemas['ResetDone']

/**
 * Fails with `2fa_required` or `2fa_invalid` for the code, and with `choice_required` as long as
 * nobody has said what happens to the keys of an account that was never confirmed.
 */
export const completeReset = (body: Schemas['CompleteReset']) => unwrap(api.POST('/api/reset/complete/', { body }))

export const requestEmailVerification = () =>
  unwrap(api.POST('/api/users/{user}/request_email_verification/', { params: ME }))

/** With its first project. The person becomes the owner. */
export const createOrganization = (body: Schemas['CreateOrganization']): Promise<Organization> =>
  unwrap(api.POST('/api/organizations/', { body }))

/** `is_pending`: a link was sent to the new address, which counts once it is opened. */
export const changeEmail = (body: Schemas['ChangeEmail']) =>
  unwrap(api.POST('/api/users/{user}/change_email/', { params: ME, body }))

/** The link that was sent to the new address stops working. */
export const cancelEmailChange = () => request<{ success: boolean }>('POST', '/api/users/@me/change_email/cancel/')

export const deleteAccount = (body: Schemas['ConfirmPassword']) =>
  unwrap(api.DELETE('/api/users/{user}/', { params: ME, body }))

/** Works only for the person whom the link was sent to. */
export const verifyEmail = (token: string) =>
  unwrap(api.POST('/api/users/{user}/verify_email/', { params: ME, body: { token } }))

/** The server remembers the last place, for the next sign-in and for plain links. */
export const setCurrentTeam = (id: number): Promise<Me> =>
  unwrap(api.PATCH('/api/users/{user}/', { params: ME, body: { set_current_team: id } }))

export const setCurrentOrganization = (id: string): Promise<Me> =>
  unwrap(api.PATCH('/api/users/{user}/', { params: ME, body: { set_current_organization: id } }))

export const displayName = (user: { name: string; email: string }) => user.name || user.email
