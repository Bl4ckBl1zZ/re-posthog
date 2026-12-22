import { fail, type MockFeature } from '@/testing/mock'
import { TEST_CODE, type World } from '@/testing/world'

import { LEVELS, type Me } from './api'

export const INVITE_TOKEN = 'invite-token'
/** Whom the invite is for. */
export const INVITED = 'sam@example.com'
export const RESET_TOKEN = 'reset-token'
export const BACKUP_CODE = 'backup-01'

export function toMe(world: World): Me {
  const current = world.organizations.find(({ id }) => id === world.organizationId)
  const organization = current && (world.totp || !current.enforce_2fa) ? current : null
  const { password: _password, ...user } = world.user
  return {
    ...user,
    has_password: true,
    is_2fa_enabled: world.totp,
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

const checkInvite = (token: string | undefined) => {
  if (token !== INVITE_TOKEN) throw fail(404, 'not_found', 'Not found.')
}

const checkReset = (token: unknown) => {
  if (token !== RESET_TOKEN) throw fail(400, 'invalid_token', 'This link has expired.', 'token')
}

export const mock: MockFeature = (world) => ({
  'GET /_preflight/': () => world.preflight,
  'GET /_health/': () => ({ version: '0.1.0', web_version: 'test' }),
  'GET /api/users/@me/': () => toMe(world),
  'PATCH /api/users/@me/': ({ body }) => {
    if (body.password !== undefined) {
      if (body.current_password !== world.user.password) {
        throw fail(400, 'incorrect_password', 'This is not your current password.', 'current_password')
      }
      world.user.password = checkPassword(body.password)
    }
    if (typeof body.name === 'string') world.user.name = body.name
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
    world.signedIn = true
    world.user = {
      ...world.user,
      name: String(body.name),
      email: String(body.email),
      password: String(body.password),
    }
    const id = '0195bbbb-0000-7000-8000-000000000009'
    const team = {
      id: 1,
      project_id: 1,
      name: 'Default',
      api_token: 'phc_project1abcdefghijklmnopqrstuvwxyzABCDEFGHIJ',
      timezone: 'UTC',
      ingested_event: false,
    }
    world.organizations = [
      {
        id,
        name: String(body.organization_name),
        membership_level: 15,
        enforce_2fa: false,
        created_at: new Date().toISOString(),
        projects: [
          { id: 1, name: String(body.project_name), effective_membership_level: LEVELS.owner, environments: [team] },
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
    } else {
      if (world.invitedHasAccount) throw fail(400, 'account_exists', 'This address has an account. Sign in first.')
      checkPassword(body.password)
      Object.assign(world.user, { name: body.name, email: INVITED })
      world.signedIn = true
    }
    return { success: true }
  },
  'POST /api/reset/': () => ({ success: true }),
  'POST /api/reset/complete/': ({ body }) => {
    checkReset(body.token)
    checkPassword(body.password)
    world.user.password = String(body.password)
    return { success: true }
  },
})
