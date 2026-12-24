import { fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'
import { ORGANIZATION_RULES, TEST_CODE, type World } from '@/testing/world'

import { LEVELS, type Me, type ResetInfo } from './api'

export const INVITE_TOKEN = 'invite-token'
/** Whom the invite is for. */
export const INVITED = 'sam@example.com'
export const RESET_TOKEN = 'reset-token'
export const VERIFY_TOKEN = 'verify-token'
export const BACKUP_CODE = 'backup-01'

/** What belongs to the reset link. Tests change it. */
export const resetLink = mockState((world) => ({
  usedUp: false,
  /** An administrator who passes the link on by hand proves nothing about the address. */
  mailed: true,
  removes_second_factor: false,
  removes_api_keys: false,
  api_keys: [] as ResetInfo['api_keys'],
  organizations: world.organizations.map(({ id, name, created_at }) => ({ id, name, joined_at: created_at })),
}))
/** The new address of the person, until they open the link. */
export const pendingEmail = mockState(() => ({ address: null as string | null }))
/** What the app keeps for the person: theme, notifications, sidebar. */
export const ownSettings = mockState((): { value: Record<string, unknown>; picture: number | null } => ({ value: {}, picture: null }))
/** Links to confirm an address. */
export const verifyLink = mockState(() => ({ usedUp: false }))

export function toMe(world: World): Me {
  const current = world.organizations.find(({ id }) => id === world.organizationId)
  const organization = current && (world.totp || !current.enforce_2fa) ? current : null
  const { password: _password, ...user } = world.user
  return {
    ...user,
    is_email_verified: world.emailVerified,
    has_password: true,
    is_2fa_enabled: world.totp,
    is_staff: world.instanceAdmin,
    can_create_organizations: world.instanceAdmin,
    pending_email: pendingEmail(world).address,
    settings: ownSettings(world).value,
    picture: ownSettings(world).picture,
    organization,
    organizations: world.organizations.map(({ id, name, membership_level }) => ({ id, name, membership_level })),
    team: organization?.teams.find(({ id }) => id === world.teamId) ?? null,
  }
}

function enterTeam(world: World, teamId: number) {
  const organization = world.organizations.find(({ teams }) => teams.some(({ id }) => id === teamId))
  if (!organization) throw fail(400, 'invalid_input', 'Project not found.', 'set_current_team')
  world.organizationId = organization.id
  world.teamId = teamId
}

const checkPassword = (password: unknown): string => {
  if (typeof password !== 'string' || password.length < 8 || password === 'password') {
    throw fail(400, 'password_too_common', 'This password is too easy to guess.', 'password')
  }
  return password
}

const confirmPassword = (world: World, body: Record<string, unknown>) => {
  if (body.current_password !== world.user.password) {
    throw fail(400, 'invalid_password', 'Your current password was incorrect.', 'current_password')
  }
}

const checkInvite = (token: string | undefined) => {
  if (token !== INVITE_TOKEN) throw fail(404, 'not_found', 'Not found.')
}

const INVALID_LINK = ['invalid_token', 'This link is not valid any more. Ask for a new one.', 'token'] as const
/** The link, and whether it needs a code. Throws if it does not work any more. */
const findReset = (world: World, token: unknown) => {
  const link = resetLink(world)
  if (token !== RESET_TOKEN || link.usedUp) throw fail(400, ...INVALID_LINK)
  return { link, needsCode: link.mailed && !world.emailVerified && world.totp && !link.removes_second_factor }
}

/** As on the server: only where it can send mail. */
export function needsConfirmed(world: World) {
  if (world.emailVerified || !world.preflight.email_service_available) return
  throw fail(400, 'email_not_verified', 'Confirm your e-mail address first, with the link that we send you.')
}

export const mock: MockFeature = (world) => ({
  'GET /_preflight/': () => world.preflight,
  'GET /_health/': () => ({ commit: 'unknown', version: '0.1.0', web_version: 'test' }),
  'GET /api/users/@me/': () => toMe(world),
  'PATCH /api/users/@me/': ({ body }) => {
    if (body.password !== undefined) {
      if (body.current_password !== world.user.password) {
        throw fail(400, 'incorrect_password', 'This is not your current password.', 'current_password')
      }
      world.user.password = checkPassword(body.password)
    }
    if (typeof body.name === 'string') world.user.name = body.name
    // Each key is replaced as a whole, as on the server.
    if (typeof body.settings === 'object') Object.assign(ownSettings(world).value, body.settings)
    if (typeof body.set_current_team === 'number') enterTeam(world, body.set_current_team)
    if (typeof body.set_current_organization === 'string') {
      const organization = world.organizations.find(({ id }) => id === body.set_current_organization)
      if (!organization) throw fail(400, 'invalid_input', 'Not found.', 'set_current_organization')
      world.organizationId = organization.id
      world.teamId = organization.teams[0]?.id ?? null
    }
    return toMe(world)
  },
  'POST /api/login/': ({ body }) => {
    if (body.email !== world.user.email || body.password !== world.user.password) {
      throw fail(400, 'invalid_credentials', 'Invalid e-mail or password.')
    }
    if (world.totp) {
      world.waitingForCode = true
      throw fail(401, '2fa_required', '2FA is required.')
    }
    world.signedIn = true
    return { success: true }
  },
  'POST /api/login/token/': ({ body }) => {
    if (!world.waitingForCode) throw fail(401, 'not_authenticated', 'Authentication credentials were not provided or are invalid.')
    if (body.token !== TEST_CODE && body.token !== BACKUP_CODE) {
      throw fail(400, '2fa_invalid', 'This code is not valid.', 'token')
    }
    world.signedIn = true
    world.waitingForCode = false
    return { success: true }
  },
  'POST /api/logout/': () => {
    world.signedIn = false
  },
  'POST /api/signup/': ({ body }) => {
    checkPassword(body.password)
    world.preflight.initiated = true
    world.emailVerified = false
    world.signedIn = true
    world.user = {
      ...world.user,
      name: String(body.name),
      email: String(body.email),
      password: String(body.password),
    }
    const id = '0195bbbb-0000-7000-8000-000000000009'
    world.newTeams = new Set([1])
    const team = {
      id: 1,
      project_id: 1,
      name: 'Default',
      api_token: 'phc_project1abcdefghijklmnopqrstuvwxyzABCDEFGHIJ',
      timezone: 'UTC',
      test_account_filters_default_checked: false,
    }
    world.organizations = [
      {
        id,
        name: String(body.organization_name),
        membership_level: 15,
        enforce_2fa: false,
        ...ORGANIZATION_RULES,
        created_at: new Date().toISOString(),
        projects: [
          { id: 1, name: String(body.project_name), is_private: false, effective_membership_level: LEVELS.owner, environments: [team] },
        ],
        teams: [team],
      },
    ]
    world.organizationId = id
    world.teamId = team.id
    return { success: true }
  },
  'GET /api/signup/:token/': ({ params }) => {
    checkInvite(params.token)
    return {
      target_email: INVITED,
      organization_name: 'Northwind',
      has_account: world.invitedHasAccount,
    }
  },
  'POST /api/signup/:token/': ({ params, body }) => {
    checkInvite(params.token)
    if (world.signedIn) {
      if (world.user.email !== INVITED) {
        throw fail(400, 'invalid_recipient', 'This invite is for another e-mail address.')
      }
      needsConfirmed(world)
    } else {
      if (world.invitedHasAccount) throw fail(400, 'account_exists', 'This address has an account. Sign in first.')
      checkPassword(body.password)
      Object.assign(world.user, { name: body.name, email: INVITED })
      world.signedIn = true
    }
    return { success: true }
  },
  'POST /api/reset/': () => ({ success: true }),
  'POST /api/reset/check/': ({ body }): ResetInfo => {
    const { link, needsCode } = findReset(world, body.token)
    return {
      email: world.user.email,
      needs_code: needsCode,
      is_email_verified: world.emailVerified,
      api_keys: link.api_keys,
      organizations: world.emailVerified ? [] : link.organizations,
      removes_second_factor: link.removes_second_factor,
      removes_api_keys: link.removes_api_keys,
    }
  },
  'POST /api/reset/complete/': ({ body }) => {
    const { link, needsCode } = findReset(world, body.token)
    checkPassword(body.password)
    if (needsCode) {
      if (body.code === undefined) throw fail(400, '2fa_required', 'Enter a code of your authenticator app or a backup code.', 'code')
      if (body.code !== TEST_CODE && body.code !== BACKUP_CODE) {
        throw fail(400, '2fa_invalid', 'This code is not valid, or was used already.', 'code')
      }
    }
    if (!world.emailVerified && !link.removes_api_keys && body.remove_api_keys === undefined && link.api_keys.length > 0) {
      throw fail(400, 'choice_required', 'This account has API keys. Say whether to remove them.', 'remove_api_keys')
    }
    const removesKeys = link.removes_api_keys || body.remove_api_keys === true
    const leaving = (body.leave_organizations ?? []) as string[]
    const removed_second_factor = link.removes_second_factor && world.totp
    const left = world.organizations.filter(({ id }) => leaving.includes(id)).length
    world.organizations = world.organizations.filter(({ id }) => !leaving.includes(id))
    if (removed_second_factor) world.totp = false
    if (link.mailed) world.emailVerified = true
    link.usedUp = true
    world.user.password = String(body.password)
    return {
      success: true,
      removed_api_keys: removesKeys ? link.api_keys.length : 0,
      removed_second_factor,
      left_organizations: left,
    }
  },
  'POST /api/users/@me/request_email_verification/': () => {
    if (!world.preflight.email_service_available) throw fail(400, 'email_not_available', 'This server cannot send mail.')
    return { success: true }
  },
  'POST /api/users/@me/verify_email/': ({ body }) => {
    const link = verifyLink(world)
    if (body.token !== VERIFY_TOKEN || link.usedUp) throw fail(400, ...INVALID_LINK)
    link.usedUp = true
    world.emailVerified = true
    const change = pendingEmail(world)
    world.user.email = change.address ?? world.user.email
    change.address = null
    return { success: true }
  },
  'POST /api/users/@me/change_email/': ({ body }) => {
    confirmPassword(world, body)
    if (body.email === INVITED) throw fail(400, 'email_taken', 'Another account has this address.', 'email')
    const is_pending = world.preflight.email_service_available
    if (is_pending) pendingEmail(world).address = String(body.email)
    else world.user.email = String(body.email)
    return { is_pending }
  },
  'POST /api/users/@me/change_email/cancel/': () => {
    pendingEmail(world).address = null
    return { success: true }
  },
  'DELETE /api/users/@me/': ({ body }) => {
    confirmPassword(world, body)
    const alone = world.organizations.filter(({ membership_level }) => membership_level === LEVELS.owner)
    if (alone.length > 0) {
      const names = alone.map(({ name }) => name).join(', ')
      throw fail(409, 'conflict', `You are the only owner of ${names}. Make someone else an owner first, or delete it.`)
    }
    world.signedIn = false
  },
  'POST /api/organizations/': ({ body }) => {
    if (!world.instanceAdmin) throw fail(403, 'permission_denied', 'Only those who manage this server can create organizations.')
    const id = 100 + world.organizations.length
    const team = { id, project_id: id, name: String(body.project_name), api_token: `phc_organization${id}`, timezone: 'UTC', test_account_filters_default_checked: false }
    const organization = {
      id: `0195bbbb-0000-7000-8000-000000000${id}`,
      name: String(body.name),
      membership_level: LEVELS.owner,
      enforce_2fa: false,
      ...ORGANIZATION_RULES,
      created_at: new Date().toISOString(),
      projects: [{ id, name: team.name, is_private: false, effective_membership_level: LEVELS.owner, environments: [team] }],
      teams: [team],
    }
    world.newTeams.add(id)
    world.organizations.push(organization)
    world.organizationId = organization.id
    world.teamId = id
    return organization
  },
})
