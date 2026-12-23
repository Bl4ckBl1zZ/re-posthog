import { type Level, LEVELS, type Organization, type Preflight, type TeamSummary } from '@/features/auth/api'

/**
 * What the fake server knows. Tests change it before or during a test:
 * `world.organizations[0].membership_level = 1`. All of it is invented.
 */
export interface World {
  signedIn: boolean
  /** The password was right, and the second factor is still missing. */
  waitingForCode: boolean
  preflight: Preflight
  user: { id: number; uuid: string; email: string; name: string; password: string }
  totp: boolean
  /** Whether the person has opened the link in the mail that asks for it. */
  emailVerified: boolean
  invitedHasAccount: boolean
  /** Runs the whole installation. */
  instanceAdmin: boolean
  organizations: Organization[]
  organizationId: string | null
  teamId: number | null
  /** Environments that have not received an event yet. */
  newTeams: Set<number>
  /** Every request so far, oldest first. */
  requests: { method: string; path: string; query: string; body: Record<string, unknown> }[]
  /** Answers before the mocks do, for example with `fail(429, ...)`. Return nothing to let one through. */
  intercept: ((request: { method: string; path: string }) => Response | Promise<Response> | undefined) | null
}

/** Bodies of the requests that changed something, such as `sent(world, 'PATCH', '/api/environments/1/')`. */
export const sent = (world: World, method: string, path: string) =>
  world.requests.filter((request) => request.method === method && request.path === path).map(({ body }) => body)

/** What members may do in a new organisation. */
export const ORGANIZATION_RULES = {
  members_can_create_projects: false,
  members_can_invite: false,
  members_can_use_personal_api_keys: true,
  members_can_see_org_members: true,
  allow_publicly_shared_resources: true,
  default_anonymize_ips: false,
  allowed_domains: [] as string[],
}

/** Gives the signed-in person another role in the first organisation. */
export function setLevel(world: World, level: Level) {
  const [organization] = world.organizations
  if (!organization) return
  organization.membership_level = level
  for (const project of organization.projects) project.effective_membership_level = level
}

/** The only code that the fake accepts as a second factor. */
export const TEST_CODE = '123456'
export const TEST_PASSWORD = 'correct horse battery'

export function createWorld(): World {
  const team = (id: number, project_id: number, name: string) => ({
    id,
    project_id,
    name,
    api_token: `phc_test${String(id).padStart(4, '0')}abcdefghijklmnopqrstuvwxyzABCDEFGH`,
    timezone: 'Europe/Berlin',
    test_account_filters_default_checked: false,
  })
  const content = (projects: { id: number; name: string; teams: TeamSummary[] }[], level: Level = LEVELS.owner) => ({
    projects: projects.map(({ id, name, teams }) => ({
      id,
      name,
      is_private: false,
      effective_membership_level: level,
      environments: teams,
    })),
    teams: projects.flatMap(({ teams }) => teams),
  })
  return {
    newTeams: new Set([2]),
    signedIn: true,
    waitingForCode: false,
    preflight: { initiated: true, email_service_available: true },
    user: {
      id: 1,
      uuid: '0195aaaa-0000-7000-8000-000000000001',
      email: 'robin@example.com',
      name: 'Robin Example',
      password: TEST_PASSWORD,
    },
    totp: false,
    emailVerified: true,
    invitedHasAccount: false,
    instanceAdmin: false,
    organizations: [
      {
        id: '0195bbbb-0000-7000-8000-000000000001',
        name: 'Northwind',
        membership_level: 15,
        enforce_2fa: false,
        ...ORGANIZATION_RULES,
        created_at: '2026-02-03T09:00:00Z',
        ...content([
          { id: 1, name: 'Web shop', teams: [team(1, 1, 'Production'), team(3, 1, 'Staging')] },
          { id: 2, name: 'Mobile app', teams: [team(2, 2, 'Default')] },
        ]),
      },
      {
        id: '0195bbbb-0000-7000-8000-000000000002',
        name: 'Side project',
        membership_level: 1,
        enforce_2fa: false,
        ...ORGANIZATION_RULES,
        created_at: '2026-05-10T09:00:00Z',
        ...content([{ id: 7, name: 'Weather bot', teams: [team(7, 7, 'Default')] }], LEVELS.member),
      },
    ],
    organizationId: '0195bbbb-0000-7000-8000-000000000001',
    teamId: 1,
    requests: [],
    intercept: null,
  }
}
