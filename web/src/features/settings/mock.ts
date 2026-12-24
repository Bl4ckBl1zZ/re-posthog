import { LEVELS, type Level } from '@/features/auth/api'
import { INVITE_TOKEN, needsConfirmed, ownSettings, RESET_TOKEN, resetLink } from '@/features/auth/mock'
import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'
import { TEST_CODE } from '@/testing/world'

import type { ApiKey, Belongings, EnvironmentSettings, Invitee, KeyValues, LoginSession, Member, PendingInvite } from './api'
import { drops, type FilterNode } from './event-filter'
import type { Listed } from './project-access'

const HOUR = 3_600_000
const ago = (hours: number) => new Date(Date.now() - hours * HOUR).toISOString()

/** Tests change these. */
export const membership = mockState((): { listed: Listed[]; belongings: Belongings; owners: string[] } => ({
  /** Who is listed in which project. */
  listed: [],
  belongings: { shared: [], subscriptions: [], api_keys: [] },
  /** The uuids of others who are owners from the start. */
  owners: [],
}))

/** What each environment has at the start. Tests change it before the app asks. */
export const starting = mockState((): { environment: Partial<EnvironmentSettings> } => ({ environment: {} }))

export const mock: MockFeature = (world) => {
  const me = () => ({ uuid: world.user.uuid, name: world.user.name, email: world.user.email, picture: ownSettings(world).picture })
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
      last_login_at: ago(26),
      is_email_verified: true,
    },
    {
      id: 'm3',
      user_id: 3,
      level: LEVELS.member,
      joined_at: ago(24 * 12),
      is_2fa_enabled: false,
      user: { uuid: 'u3', name: 'Alex Placeholder', email: 'alex@example.com' },
      last_login_at: null,
      is_email_verified: false,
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
      name: '',
      projects: [],
    },
  ]
  let personalKeys: ApiKey[] = [
    {
      id: 'k1',
      label: 'Nightly export',
      mask_value: 'phx_...x7Qa',
      scopes: ['insight:read', 'query:read'],
      description: '',
      expires_at: null,
      scoped_teams: null,
      scoped_organizations: null,
      created_at: ago(24 * 40),
      last_used_at: ago(9),
    },
  ]
  const serverKeys = new Map<string | undefined, ApiKey[]>()
  let sessions: LoginSession[] = [
    { id: 's1', created_at: ago(30), last_seen_at: ago(0), user_agent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36', is_current: true, place: 'Berlin, Germany', method: 'password' },
    { id: 's2', created_at: ago(24 * 6), last_seen_at: ago(20), user_agent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1', is_current: false, place: 'Hamburg, Germany', method: 'two_factor' },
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
      ...starting(world).environment,
      ...settings.get(team.id),
      settings: { ...starting(world).environment.settings, ...settings.get(team.id)?.settings },
      id: team.id,
      name: team.name,
      api_token: team.api_token,
      timezone: team.timezone,
      ingested_event: !world.newTeams.has(team.id),
    }
  }
  const newValue = (prefix: string) => {
    const id = String(nextId++)
    return { mask_value: `${prefix}_...z${id}`, value: `${prefix}_example_value_shown_once_z${id}` }
  }
  const createKey = (body: Record<string, unknown>, prefix: string): ApiKey => ({
    id: `k${nextId++}`,
    created_at: new Date().toISOString(),
    last_used_at: null,
    ...(body as unknown as KeyValues),
    ...newValue(prefix),
  })
  /** Changes one of a list and answers with it, or with nothing found. */
  const changeKey = (keys: ApiKey[], id: string | undefined, change: object) => {
    const key = keys.find((one) => one.id === id)
    if (!key) throw fail(404, 'not_found', 'Not found.')
    return Object.assign(key, change)
  }
  const rollKey = (keys: ApiKey[], id: string | undefined, prefix: string) => {
    const { value, mask_value } = newValue(prefix)
    return { ...changeKey(keys, id, { mask_value }), value }
  }
  /** As stored: the value is only in the first answer. */
  const stored = ({ value: _value, ...key }: ApiKey): ApiKey => key

  return {
    'PATCH /api/projects/:project/': ({ params, body }) => {
      for (const { projects } of world.organizations) {
        const project = projects.find(({ id }) => id === Number(params.project))
        if (project) return Object.assign(project, body)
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
      const key = { ...createKey(body, 'phs'), created_by: { ...me(), picture: null }, last_rolled_at: null }
      serverKeys.set(params.team, [...(serverKeys.get(params.team) ?? []), stored(key)])
      return key
    },
    'DELETE /api/environments/:team/project_secret_api_keys/:id/': ({ params }) => {
      serverKeys.set(params.team, (serverKeys.get(params.team) ?? []).filter(({ id }) => id !== params.id))
    },
    'PATCH /api/environments/:team/project_secret_api_keys/:id/': ({ params, body }) => changeKey(serverKeys.get(params.team) ?? [], params.id, body),
    'POST /api/environments/:team/project_secret_api_keys/:id/roll/': ({ params }) => {
      const keys = serverKeys.get(params.team) ?? []
      changeKey(keys, params.id, { last_rolled_at: new Date().toISOString() })
      return rollKey(keys, params.id, 'phs')
    },
    // The names and how many of each arrived.
    'POST /api/projects/:team/event_filter/try/': ({ body }) => {
      const events = [
        { event: '$pageview', distinct_id: 'ann', total: 700 },
        { event: '$autocapture', distinct_id: 'ann', total: 250 },
        { event: 'health check', distinct_id: 'robot-7', total: 50 },
      ].map(({ event, distinct_id, total }) => ({ event, total, dropped: drops(body.filter as FilterNode, { event_name: event, distinct_id }) ? total : 0 }))
      const dropped = events.filter((one) => one.dropped > 0).sort((a, b) => b.dropped - a.dropped)
      return { total: 1000, dropped: dropped.reduce((sum, one) => sum + one.dropped, 0), events: dropped }
    },
    'POST /api/environments/:team/apply_test_account_filter/': () => ({ changed: 4 }),
    'GET /api/personal_api_keys/': () => personalKeys,
    'POST /api/personal_api_keys/': ({ body }) => {
      const key = createKey(body, 'phx')
      personalKeys = [...personalKeys, stored(key)]
      return key
    },
    'PATCH /api/personal_api_keys/:id/': ({ params, body }) => changeKey(personalKeys, params.id, body),
    'POST /api/personal_api_keys/:id/roll/': ({ params }) => rollKey(personalKeys, params.id, 'phx'),
    'DELETE /api/personal_api_keys/:id/': ({ params }) => {
      personalKeys = personalKeys.filter(({ id }) => id !== params.id)
    },
    'GET /api/organizations/:id/': ({ params }) => organization(params.id),
    'GET /api/organizations/:id/project_members/': ({ params }) => {
      requireAdmin(organization(params.id).membership_level)
      return { results: membership(world).listed }
    },
    'GET /api/projects/:project/members/': ({ params }) => {
      const people = [me(), ...others.map(({ user }) => user)]
      const listed = membership(world).listed.filter(({ project_id }) => project_id === Number(params.project))
      return page(listed.flatMap(({ user, is_admin }) => people.filter(({ uuid }) => uuid === user).map((one) => ({ user: one, is_admin }))))
    },
    'PUT /api/projects/:project/members/:user/': ({ params, body }) => {
      const state = membership(world)
      const project_id = Number(params.project)
      state.listed = [
        ...state.listed.filter((one) => one.project_id !== project_id || one.user !== params.user),
        { project_id, user: params.user ?? '', is_admin: body.is_admin === true },
      ]
    },
    'DELETE /api/projects/:project/members/:user/': ({ params }) => {
      const state = membership(world)
      state.listed = state.listed.filter((one) => one.project_id !== Number(params.project) || one.user !== params.user)
    },
    'POST /api/projects/:project/move/': ({ params, body }) => {
      const id = Number(params.project)
      const from = world.organizations.find(({ projects }) => projects.some((project) => project.id === id))
      const to = organization(String(body.organization_id))
      const project = from?.projects.find((one) => one.id === id)
      if (!from || !project) throw fail(404, 'not_found', 'Not found.')
      from.projects = from.projects.filter((one) => one !== project)
      from.teams = from.teams.filter(({ project_id }) => project_id !== id)
      to.projects.push(project)
      to.teams.push(...project.environments)
      return project
    },
    'PUT /api/users/@me/picture/': () => {
      const own = ownSettings(world)
      own.picture = (own.picture ?? 0) + 1
      return { picture: own.picture }
    },
    'DELETE /api/users/@me/picture/': () => void (ownSettings(world).picture = null),
    'GET /api/organizations/:id/members/:user/belongings/': () => membership(world).belongings,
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
      const self: Member = {
        id: 'm1',
        user_id: world.user.id,
        level: organization(params.id).membership_level,
        joined_at: ago(24 * 300),
        is_2fa_enabled: world.totp,
        last_login_at: ago(1),
        is_email_verified: world.emailVerified,
        user: me(),
      }
      const { owners } = membership(world)
      return page([self, ...others.map((one) => (owners.includes(one.user.uuid) ? { ...one, level: LEVELS.owner } : one))])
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
    'GET /api/organizations/:id/invites/': () => page(invites),
    'POST /api/organizations/:id/invites/bulk/': ({ params, body }) => {
      const { membership_level, members_can_invite } = organization(params.id)
      if (!members_can_invite) requireAdmin(membership_level)
      const asked = body.invites as Invitee[]
      asked.forEach(({ target_email }, index) => {
        const attr = `invites.${index}.target_email`
        if (target_email === 'broken@example.com') throw fail(400, 'invalid_recipient', 'Mail to this address is refused.', attr)
        if (others.some(({ user }) => user.email === target_email)) throw fail(400, 'invalid_input', 'This person is already a member.', attr)
      })
      const isMailed = world.preflight.email_service_available && body.send_email !== false
      return asked.map((one) => {
        const invite: PendingInvite = {
          id: `i${nextId++}`,
          ...one,
          created_at: new Date().toISOString(),
          created_by: me(),
          is_expired: false,
          expires_at: ago(-72),
          invite_link: isMailed ? null : `https://analytics.example/signup/${INVITE_TOKEN}`,
        }
        invites = [...invites.filter((old) => old.target_email !== one.target_email), invite]
        return { ...invite, emailing_attempt_made: isMailed }
      })
    },
    'POST /api/organizations/:id/invites/:invite/resend/': ({ params }) => {
      const invite = invites.find(({ id }) => id === params.invite)
      if (!invite) throw fail(404, 'not_found', 'Not found.')
      const isMailed = world.preflight.email_service_available
      Object.assign(invite, { is_expired: false, expires_at: ago(-72), invite_link: isMailed ? null : `https://analytics.example/signup/${INVITE_TOKEN}` })
      return { ...invite, emailing_attempt_made: isMailed }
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
