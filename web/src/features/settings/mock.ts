import { LEVELS, type Level } from '@/features/auth/api'
import { INVITE_TOKEN, needsConfirmed, RESET_TOKEN, resetLink } from '@/features/auth/mock'
import { fail, type MockFeature, page } from '@/testing/mock'
import { TEST_CODE } from '@/testing/world'

import type { Activity, ApiKey, EnvironmentSettings, LoginSession, Member, PendingInvite } from './api'

const HOUR = 3_600_000
const ago = (hours: number) => new Date(Date.now() - hours * HOUR).toISOString()

export const mock: MockFeature = (world) => {
  let nextId = 100
  const settings = new Map<number, Partial<EnvironmentSettings>>()
  const others: Member[] = [
    {
      id: 'm2',
      user_id: 2,
      level: LEVELS.admin,
      joined_at: ago(24 * 90),
      is_2fa_enabled: true,
      user: { uuid: 'u2', name: 'Kim Sample', email: 'kim@example.com' },
    },
    {
      id: 'm3',
      user_id: 3,
      level: LEVELS.member,
      joined_at: ago(24 * 12),
      is_2fa_enabled: false,
      user: { uuid: 'u3', name: 'Alex Placeholder', email: 'alex@example.com' },
    },
  ]
  let invites: PendingInvite[] = [
    {
      id: 'i1',
      target_email: 'old@example.com',
      level: LEVELS.member,
      created_at: ago(24 * 9),
      expires_at: ago(24 * 6),
      is_expired: true,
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
  const serverKeys = new Map<string | undefined, ApiKey[]>()
  let sessions: LoginSession[] = [
    { id: 's1', created_at: ago(30), last_seen_at: ago(0), user_agent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36', is_current: true },
    { id: 's2', created_at: ago(24 * 6), last_seen_at: ago(20), user_agent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1', is_current: false },
    { id: 's3', created_at: ago(24 * 20), last_seen_at: ago(24 * 8), user_agent: 'Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0', is_current: false },
  ]
  let backupCodes = 0
  const newCodes = () => {
    const codes = Array.from({ length: 10 }, (_, index) => `test-code-${String(index + 1).padStart(2, '0')}`)
    backupCodes = codes.length
    return { backup_codes: codes }
  }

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
  const requirePassword = (password: unknown) => {
    if (password !== world.user.password) {
      throw fail(400, 'invalid_password', 'This is not your current password.', 'current_password')
    }
  }
  const requireAdmin = (level: number) => {
    if (level < LEVELS.admin) throw fail(403, 'permission_denied', 'You do not have permission to do this.')
  }
  const toSettings = (teamId: string | undefined): EnvironmentSettings => {
    const { team } = place(teamId)
    return {
      week_start_day: 0,
      anonymize_ips: false,
      cookieless_enabled: false,
      drop_events_older_than_seconds: null,
      event_retention_days: null,
      session_recording_opt_in: false,
      replay_retention_days: 30,
      person_properties_current: true,
      person_processing_opt_out: false,
      test_account_filters: [],
      path_cleaning_filters: [],
      app_urls: [team.id === 1 ? 'https://shop.example.com' : `https://app${team.id}.example.com`],
      settings: {},
      ...settings.get(team.id),
      id: team.id,
      name: team.name,
      api_token: team.api_token,
      timezone: team.timezone,
      ingested_event: !world.newTeams.has(team.id),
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
    'PATCH /api/projects/:project/': ({ params, body }) => {
      for (const { projects } of world.organizations) {
        const project = projects.find(({ id }) => id === Number(params.project))
        if (project) return Object.assign(project, { name: body.name })
      }
      throw fail(404, 'not_found', 'Not found.')
    },
    'DELETE /api/projects/:project/': ({ params }) => {
      const id = Number(params.project)
      const home = world.organizations.find(({ projects }) => projects.some((project) => project.id === id))
      // Administrators of only the project cannot do this.
      requireAdmin(home?.membership_level ?? LEVELS.member)
      for (const owner of world.organizations) {
        owner.projects = owner.projects.filter((project) => project.id !== id)
        owner.teams = owner.teams.filter(({ project_id }) => project_id !== id)
      }
      world.teamId = null
    },
    'POST /api/projects/:project/environments/': ({ params, body }) => {
      const home = world.organizations.find(({ projects }) => projects.some(({ id }) => id === Number(params.project)))
      const project = home?.projects.find(({ id }) => id === Number(params.project))
      if (!home || !project) throw fail(404, 'not_found', 'Not found.')
      requireAdmin(project.effective_membership_level)
      const id = nextId++
      const team = {
        id,
        project_id: project.id,
        name: String(body.name),
        api_token: `phc_environment${id}abcdefghijklmnopqrstuvwxyzAB`,
        timezone: 'UTC',
        test_account_filters_default_checked: false,
      }
      world.newTeams.add(id)
      project.environments.push(team)
      home.teams.push(team)
      return toSettings(String(id))
    },
    'DELETE /api/environments/:team/': ({ params }) => {
      const id = Number(params.team)
      for (const owner of world.organizations) {
        owner.teams = owner.teams.filter((team) => team.id !== id)
        for (const project of owner.projects) project.environments = project.environments.filter((team) => team.id !== id)
      }
    },
    'GET /api/environments/:team/': ({ params }) => toSettings(params.team),
    'PATCH /api/environments/:team/': ({ params, body }) => {
      const { project, team } = place(params.team)
      requireAdmin(project.effective_membership_level)
      const { timezone, name, ...rest } = body as Partial<EnvironmentSettings>
      if (name !== undefined) team.name = name
      if (rest.app_urls?.some((url) => !/^https?:\/\//.test(url))) {
        throw fail(400, 'invalid_input', 'Each address must start with http:// or https://.', 'app_urls')
      }
      if (timezone !== undefined) team.timezone = timezone
      const merged = { ...settings.get(team.id)?.settings, ...rest.settings }
      settings.set(team.id, { ...settings.get(team.id), ...rest, settings: merged })
      return toSettings(params.team)
    },
    'PATCH /api/environments/:team/reset_token/': ({ params }) => {
      place(params.team).team.api_token = `phc_new${nextId++}abcdefghijklmnopqrstuvwxyzABCDEFGHIJ`
      return toSettings(params.team)
    },
    'GET /api/environments/:team/project_secret_api_keys/': ({ params }) => serverKeys.get(params.team) ?? [],
    'POST /api/environments/:team/project_secret_api_keys/': ({ params, body }) => {
      const key = createKey(body, 'phs')
      serverKeys.set(params.team, [...(serverKeys.get(params.team) ?? []), stored(key)])
      return key
    },
    'DELETE /api/environments/:team/project_secret_api_keys/:id/': ({ params }) => {
      serverKeys.set(params.team, (serverKeys.get(params.team) ?? []).filter(({ id }) => id !== params.id))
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
      if (body.enforce_2fa === true && !world.totp) {
        throw fail(400, 'invalid_input', 'Set up your own second factor first.', 'enforce_2fa')
      }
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
      if (!owner.members_can_create_projects) requireAdmin(owner.membership_level)
      const id = nextId++
      const team = {
        id,
        project_id: id,
        name: 'Default',
        api_token: `phc_project${id}abcdefghijklmnopqrstuvwxyzABCDEF`,
        timezone: 'UTC',
        test_account_filters_default_checked: false,
      }
      world.newTeams.add(id)
      const project = {
        id,
        name: String(body.name),
        is_private: false,
        effective_membership_level: Math.max(owner.membership_level, LEVELS.admin),
        environments: [team],
      }
      owner.projects.push(project)
      owner.teams.push(team)
      return project
    },
    'GET /api/organizations/:id/members/': ({ params }) => {
      const { password: _password, id: user_id, ...user } = world.user
      const self: Member = {
        id: 'm1',
        user_id,
        level: organization(params.id).membership_level,
        joined_at: ago(24 * 300),
        is_2fa_enabled: world.totp,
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
    'POST /api/organizations/:id/members/:user/password_reset/': ({ body }) => {
      const mailed = world.preflight.email_service_available
      Object.assign(resetLink(world), {
        mailed,
        removes_second_factor: body.remove_second_factor === true,
        removes_api_keys: body.remove_api_keys === true,
      })
      return { link: mailed ? null : `https://analytics.example/reset/${RESET_TOKEN}` }
    },
    'DELETE /api/organizations/:id/members/:user/': ({ params }) => {
      const index = others.findIndex(({ user }) => user.uuid === params.user)
      if (index >= 0) others.splice(index, 1)
    },
    'GET /api/organizations/:id/activity_log/': ({ params, query }) => {
      const { id, membership_level } = organization(params.id)
      requireAdmin(membership_level)
      const before = Number(query.get('before') ?? Infinity)
      const all = Array.from({ length: 60 }, (_, index): Activity => {
        const entry = {
          id: 60 - index,
          organization_id: id,
          created_at: ago(index * 7 + 1),
          user: index % 3 === 0 ? { uuid: 'u2', name: 'Kim Sample', email: 'kim@example.com' } : null,
        }
        return index % 2 === 0
          ? { ...entry, scope: 'Team', item_id: '1', team_id: 1, activity: 'updated', detail: { fields: ['timezone', 'app_urls'] } }
          : { ...entry, scope: 'Project', item_id: '1', team_id: null, activity: 'created', detail: {} }
      })
      const scope = query.get('scope')
      const found = all.filter((entry) => entry.id < before && (scope === null || entry.scope === scope))
      return { results: found.slice(0, Number(query.get('limit') ?? 100)) }
    },
    'GET /api/organizations/:id/invites/': () => page(invites),
    'POST /api/organizations/:id/invites/': ({ body }) => {
      if (body.target_email === 'broken@example.com') throw fail(400, 'invalid_recipient', 'Mail to this address is refused.', 'target_email')
      if (others.some(({ user }) => user.email === body.target_email)) {
        throw fail(400, 'invalid_input', 'This person is already a member.', 'target_email')
      }
      const invite: PendingInvite = {
        id: `i${nextId++}`,
        target_email: String(body.target_email),
        level: body.level as Level,
        created_at: new Date().toISOString(),
        is_expired: false,
        expires_at: ago(-72),
      }
      invites = [...invites, invite]
      const sent = world.preflight.email_service_available && body.send_email !== false
      return {
        ...invite,
        emailing_attempt_made: sent,
        invite_link: sent ? null : `https://analytics.example/signup/${INVITE_TOKEN}`,
      }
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
    'POST /api/users/@me/two_factor_start_setup/': ({ body }) => {
      requirePassword(body.current_password)
      needsConfirmed(world)
      const secret = 'JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP'
      return { secret, otpauth_url: `otpauth://totp/Analytics:robin%40example.com?secret=${secret}&issuer=Analytics` }
    },
    'POST /api/users/@me/two_factor_validate/': ({ body }) => {
      if (body.token !== TEST_CODE) throw fail(400, 'token_invalid', 'This code is not valid.', 'token')
      world.totp = true
      return newCodes()
    },
    'POST /api/users/@me/two_factor_backup_codes/': ({ body }) => {
      requirePassword(body.current_password)
      return newCodes()
    },
    'POST /api/users/@me/two_factor_disable/': ({ body }) => {
      requirePassword(body.current_password)
      world.totp = false
      return { success: true }
    },
  }
}
