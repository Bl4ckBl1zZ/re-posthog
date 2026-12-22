import { LEVELS, type Level } from '@/features/auth/api'
import { INVITE_TOKEN } from '@/features/auth/mock'
import { fail, type MockFeature, page } from '@/testing/mock'
import { TEST_CODE } from '@/testing/world'

import type { ApiKey, LoginSession, Member, PendingInvite, ProjectSettings } from './api'

const HOUR = 3_600_000
const ago = (hours: number) => new Date(Date.now() - hours * HOUR).toISOString()

export const mock: MockFeature = (world) => {
  let nextId = 100
  const settings = new Map<number, Partial<ProjectSettings>>()
  const others: Member[] = [
    {
      id: 'm2',
      level: LEVELS.admin,
      joined_at: ago(24 * 90),
      is_2fa_enabled: true,
      last_login: ago(3),
      user: { uuid: 'u2', first_name: 'Kim', last_name: 'Sample', email: 'kim@example.com' },
    },
    {
      id: 'm3',
      level: LEVELS.member,
      joined_at: ago(24 * 12),
      is_2fa_enabled: false,
      last_login: null,
      user: { uuid: 'u3', first_name: 'Alex', last_name: 'Placeholder', email: 'alex@example.com' },
    },
  ]
  let invites: PendingInvite[] = [
    {
      id: 'i1',
      target_email: 'old@example.com',
      level: LEVELS.member,
      created_at: ago(24 * 9),
      is_expired: true,
      emailing_attempt_made: true,
    },
  ]
  let personalKeys: ApiKey[] = [
    {
      id: 'k1',
      label: 'Nightly export',
      mask_value: 'phx_...x7Qa',
      scopes: ['insight:read', 'query:read'],
      created_at: ago(24 * 40),
      last_used_at: ago(9),
    },
  ]
  let serverKeys: ApiKey[] = []
  let sessions: LoginSession[] = [
    { id: 's1', created_at: ago(30), last_activity: ago(0), device: 'Chrome 143 on Windows', is_current: true },
    { id: 's2', created_at: ago(24 * 6), last_activity: ago(20), device: 'Safari 26 on iOS', is_current: false },
    { id: 's3', created_at: ago(24 * 20), last_activity: ago(24 * 8), device: 'Firefox 146 on Linux', is_current: false },
  ]
  let backupCodes = 0

  const organization = (id: string | undefined) => {
    const found = world.organizations.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const place = (teamId: string | undefined) => {
    for (const item of world.organizations) {
      const team = item.teams.find(({ id }) => id === Number(teamId))
      const project = item.projects.find(({ id }) => id === team?.project_id)
      if (team && project) return { organization: item, team, project }
    }
    throw fail(404, 'not_found', 'Not found.')
  }
  const requireAdmin = (level: Level) => {
    if (level < LEVELS.admin) throw fail(403, 'permission_denied', 'You do not have permission to do this.')
  }
  const toSettings = (teamId: string | undefined): ProjectSettings => {
    const { team, project } = place(teamId)
    return {
      week_start_day: 0,
      anonymize_ips: false,
      app_urls: ['https://shop.example.com'],
      ...settings.get(team.id),
      id: team.id,
      name: project.name,
      api_token: team.api_token,
      timezone: team.timezone,
    }
  }
  const createKey = (body: Record<string, unknown>, prefix: string): ApiKey => {
    const id = String(nextId++)
    return {
      id: `k${id}`,
      label: String(body.label),
      mask_value: `${prefix}_...z${id}`,
      scopes: body.scopes as string[],
      created_at: new Date().toISOString(),
      last_used_at: null,
      value: `${prefix}_example_value_shown_once_z${id}`,
    }
  }
  /** As stored: the value is only in the first answer. */
  const stored = ({ value: _value, ...key }: ApiKey): ApiKey => key

  return {
    'GET /api/projects/:team/': ({ params }) => toSettings(params.team),
    'PATCH /api/projects/:team/': ({ params, body }) => {
      const { organization: owner, team, project } = place(params.team)
      requireAdmin(owner.membership_level)
      const { name, timezone, ...rest } = body as Partial<ProjectSettings>
      if (rest.app_urls?.some((url) => !/^https?:\/\//.test(url))) {
        throw fail(400, 'invalid_input', 'Each address must start with http:// or https://.', 'app_urls')
      }
      if (name !== undefined) project.name = name
      if (timezone !== undefined) team.timezone = timezone
      settings.set(team.id, { ...settings.get(team.id), ...rest })
      return toSettings(params.team)
    },
    'DELETE /api/projects/:team/': ({ params }) => {
      const { organization: owner, project } = place(params.team)
      requireAdmin(owner.membership_level)
      owner.projects = owner.projects.filter(({ id }) => id !== project.id)
      owner.teams = owner.teams.filter(({ project_id }) => project_id !== project.id)
      world.teamId = null
    },
    'PATCH /api/projects/:team/reset_token/': ({ params }) => {
      place(params.team).team.api_token = `phc_new${nextId++}abcdefghijklmnopqrstuvwxyzABCDEFGHIJ`
      return toSettings(params.team)
    },
    'GET /api/projects/:team/project_secret_api_keys/': () => page(serverKeys),
    'POST /api/projects/:team/project_secret_api_keys/': ({ body }) => {
      const key = createKey(body, 'phs')
      serverKeys = [...serverKeys, stored(key)]
      return key
    },
    'DELETE /api/projects/:team/project_secret_api_keys/:id/': ({ params }) => {
      serverKeys = serverKeys.filter(({ id }) => id !== params.id)
    },
    'GET /api/personal_api_keys/': () => personalKeys,
    'POST /api/personal_api_keys/': ({ body }) => {
      const key = createKey(body, 'phx')
      personalKeys = [...personalKeys, stored(key)]
      return key
    },
    'DELETE /api/personal_api_keys/:id/': ({ params }) => {
      personalKeys = personalKeys.filter(({ id }) => id !== params.id)
    },
    'PATCH /api/organizations/:id/': ({ params, body }) => {
      const found = organization(params.id)
      requireAdmin(found.membership_level)
      return Object.assign(found, body)
    },
    'DELETE /api/organizations/:id/': ({ params }) => {
      const { id } = organization(params.id)
      world.organizations = world.organizations.filter((item) => item.id !== id)
      world.organizationId = world.organizations[0]?.id ?? null
      world.teamId = null
    },
    'POST /api/organizations/:id/projects/': ({ params, body }) => {
      const owner = organization(params.id)
      requireAdmin(owner.membership_level)
      const project = { id: nextId++, name: String(body.name) }
      owner.projects.push(project)
      owner.teams.push({
        id: project.id,
        project_id: project.id,
        name: 'Default',
        api_token: `phc_project${project.id}abcdefghijklmnopqrstuvwxyzABCDEF`,
        timezone: 'UTC',
        ingested_event: false,
      })
      return project
    },
    'GET /api/organizations/:id/members/': ({ params }) => {
      const { password: _password, id: _id, ...user } = world.user
      const self: Member = {
        id: 'm1',
        level: organization(params.id).membership_level,
        joined_at: ago(24 * 300),
        is_2fa_enabled: world.totp,
        last_login: ago(30),
        user,
      }
      return page([self, ...others])
    },
    'PATCH /api/organizations/:id/members/:user/': ({ params, body }) => {
      const member = others.find(({ user }) => user.uuid === params.user)
      if (!member) throw fail(404, 'not_found', 'Not found.')
      member.level = body.level as Level
      return member
    },
    'DELETE /api/organizations/:id/members/:user/': ({ params }) => {
      const index = others.findIndex(({ user }) => user.uuid === params.user)
      if (index >= 0) others.splice(index, 1)
    },
    'GET /api/organizations/:id/invites/': () => page(invites),
    'POST /api/organizations/:id/invites/': ({ body }) => {
      if (others.some(({ user }) => user.email === body.target_email)) {
        throw fail(400, 'invalid_input', 'This person is already a member.', 'target_email')
      }
      const invite: PendingInvite = {
        id: `i${nextId++}`,
        target_email: String(body.target_email),
        level: body.level as Level,
        created_at: new Date().toISOString(),
        is_expired: false,
        emailing_attempt_made: world.preflight.email_service_available,
      }
      invites = [...invites, invite]
      return { ...invite, token: INVITE_TOKEN }
    },
    'DELETE /api/organizations/:id/invites/:invite/': ({ params }) => {
      invites = invites.filter(({ id }) => id !== params.invite)
    },
    'GET /api/users/@me/login_sessions/': () => sessions,
    'DELETE /api/users/@me/login_sessions/:id/': ({ params }) => {
      sessions = sessions.filter(({ id }) => id !== params.id)
    },
    'POST /api/users/@me/login_sessions/revoke_others/': () => {
      sessions = sessions.filter(({ is_current }) => is_current)
      return { success: true }
    },
    'GET /api/users/@me/two_factor_status/': () => ({
      is_enabled: world.totp,
      backup_codes_remaining: world.totp ? backupCodes : 0,
    }),
    'GET /api/users/@me/two_factor_start_setup/': () => ({ success: true, secret: 'JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP' }),
    'POST /api/users/@me/two_factor_validate/': ({ body }) => {
      if (body.token !== TEST_CODE) throw fail(400, 'token_invalid', 'This code is not valid.', 'token')
      world.totp = true
      return { success: true }
    },
    'POST /api/users/@me/two_factor_backup_codes/': () => {
      const codes = Array.from({ length: 10 }, (_, index) => `test-code-${String(index + 1).padStart(2, '0')}`)
      backupCodes = codes.length
      return { backup_codes: codes }
    },
    'POST /api/users/@me/two_factor_disable/': () => {
      world.totp = false
      return { success: true }
    },
  }
}
