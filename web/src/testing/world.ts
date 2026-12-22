import type { Level, Organization, Preflight } from '@/features/auth/api'

/**
 * What the fake server knows. Tests change it before or during a test:
 * `world.organizations[0].membership_level = 1`. All of it is invented.
 */
export interface World {
  signedIn: boolean
  /** The password was right, and the second factor is still missing. */
  waitingForCode: boolean
  preflight: Preflight
  user: { id: number; uuid: string; email: string; first_name: string; last_name: string; password: string }
  totp: boolean
  organizations: (Organization & { membership_level: Level })[]
  organizationId: string | null
  teamId: number | null
}

/** The only code that the fake accepts as a second factor. */
export const TEST_CODE = '123456'
export const TEST_PASSWORD = 'correct horse battery'

export function createWorld(): World {
  const team = (id: number, project_id: number, name: string, ingested_event = true) => ({
    id,
    project_id,
    name,
    api_token: `phc_test${String(id).padStart(4, '0')}abcdefghijklmnopqrstuvwxyzABCDEFGH`,
    timezone: 'Europe/Berlin',
    ingested_event,
  })
  return {
    signedIn: true,
    waitingForCode: false,
    preflight: { initiated: true, email_service_available: true },
    user: {
      id: 1,
      uuid: '0195aaaa-0000-7000-8000-000000000001',
      email: 'robin@example.com',
      first_name: 'Robin',
      last_name: 'Example',
      password: TEST_PASSWORD,
    },
    totp: false,
    organizations: [
      {
        id: '0195bbbb-0000-7000-8000-000000000001',
        name: 'Northwind',
        membership_level: 15,
        enforce_2fa: false,
        created_at: '2026-02-03T09:00:00Z',
        projects: [
          { id: 1, name: 'Web shop' },
          { id: 2, name: 'Mobile app' },
        ],
        teams: [team(1, 1, 'Production'), team(3, 1, 'Staging'), team(2, 2, 'Default', false)],
      },
      {
        id: '0195bbbb-0000-7000-8000-000000000002',
        name: 'Side project',
        membership_level: 1,
        enforce_2fa: false,
        created_at: '2026-05-10T09:00:00Z',
        projects: [{ id: 7, name: 'Weather bot' }],
        teams: [team(7, 7, 'Default')],
      },
    ],
    organizationId: '0195bbbb-0000-7000-8000-000000000001',
    teamId: 1,
  }
}
