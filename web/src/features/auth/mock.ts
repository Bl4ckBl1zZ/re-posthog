import { fail, type MockFeature } from '@/testing/mock'
import { TEST_CODE, type World } from '@/testing/world'

import type { Me } from './api'

export const INVITE_TOKEN = 'invite-token'
export const RESET_TOKEN = 'reset-token'
export const BACKUP_CODE = 'backup-01'

export function toMe(world: World): Me {
  const organization = world.organizations.find(({ id }) => id === world.organizationId) ?? null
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
  if (token !== INVITE_TOKEN) throw fail(400, 'invalid_input', 'This invite has expired.')
}

const checkReset = (token: unknown) => {
  if (token !== RESET_TOKEN) throw fail(400, 'invalid_token', 'This link has expired.', 'token')
}

export const mock: MockFeature = (world) => ({
  'GET /_preflight/': () => world.preflight,
  'GET /api/users/@me/': () => toMe(world),
  'PATCH /api/users/@me/': ({ body }) => {
    if (body.password !== undefined) {
      if (body.current_password !== world.user.password) {
        throw fail(400, 'incorrect_password', 'This is not your current password.', 'current_password')
      }
      world.user.password = checkPassword(body.password)
    }
    if (typeof body.first_name === 'string') world.user.first_name = body.first_name
    if (typeof body.last_name === 'string') world.user.last_name = body.last_name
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
    if (!world.waitingForCode) throw fail(400, '2fa_expired', 'Your sign-in has expired. Start again.')
    if (body.token !== TEST_CODE && body.token !== BACKUP_CODE) {
      throw fail(400, '2fa_invalid', 'This code is not valid.', 'token')
    }
    world.signedIn = true
    world.waitingForCode = false
    return { success: true }
  },
  'POST /logout/': () => {
    world.signedIn = false
  },
  'POST /api/signup/': ({ body }) => {
    checkPassword(body.password)
    world.preflight.initiated = true
    world.signedIn = true
    world.user = {
      ...world.user,
      first_name: String(body.first_name),
      last_name: '',
      email: String(body.email),
      password: String(body.password),
    }
    const id = '0195bbbb-0000-7000-8000-000000000009'
    world.organizations = [
      {
        id,
        name: String(body.organization_name),
        membership_level: 15,
        enforce_2fa: false,
        created_at: new Date().toISOString(),
        projects: [],
        teams: [],
      },
    ]
    world.organizationId = id
    world.teamId = null
    return { success: true }
  },
  'GET /api/signup/:token/': ({ params }) => {
    checkInvite(params.token)
    return { target_email: 'sam@example.com', organization_name: 'Northwind' }
  },
  'POST /api/signup/:token/': ({ params, body }) => {
    checkInvite(params.token)
    if (!world.signedIn) {
      checkPassword(body.password)
      Object.assign(world.user, { first_name: body.first_name, last_name: '', email: 'sam@example.com' })
      world.signedIn = true
    }
    return { success: true }
  },
  'POST /api/reset/': () => ({ success: true }),
  'GET /api/reset/:user/': ({ query }) => {
    checkReset(query.get('token'))
  },
  'POST /api/reset/:user/': ({ body }) => {
    checkReset(body.token)
    checkPassword(body.password)
    world.user.password = String(body.password)
    return { success: true }
  },
})
