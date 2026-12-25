import { fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { Deletion, InstanceStatus, Job } from './api'

const GB = 1024 ** 3
const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString()

const status = (): InstanceStatus => ({
  version: '0.1.0',
  web_version: '3f9a1c',
  postgres: { version: '18.7', size_bytes: 0.4 * GB },
  clickhouse: { version: '26.8.72.6', size_bytes: 12.5 * GB },
  log: ['events', 'replay'].map((stream) => ({
    stream,
    level: 'ok',
    size_bytes: 0.8 * GB,
    waiting_bytes: 2_400_000,
    room_bytes: 19 * GB,
    oldest_seconds: 86_000,
    consumers: [{ name: 'ingest', lag_records: 120, lag_seconds: 1 }],
    problems: [],
  })),
  log_failure: null,
  ingestion: {
    events_stored: 1_240_500,
    events_shortened: 0,
    events_skipped: { duplicate: 210 },
    events_parked: 0,
    exceptions_waiting: 0,
    exceptions_waiting_seconds: 0,
    parked_files_damaged: 0,
    stopped: {},
    records_lost: 0,
    batches: 9100,
    inserts_without_sessions: 0,
    last_batch_events: 340,
    last_batch_bytes: 410_000,
    last_batch_ms: 90,
    errors: {},
    ingest: { records: 120, seconds: 1 },
    mirror_events: null,
    mirror_replay: null,
  },
  recordings: { lag_records: 4, lag_seconds: 2, stored_bytes: 3 * GB, errors: 0 },
  persons: { waiting_rows: 12, lag_seconds: 1, failures: 0 },
  disks: [{ name: 'data', free_bytes: 210 * GB, total_bytes: 400 * GB }],
  tables: [
    { database: 'clickhouse', name: 'events', rows: 84_000_000, size_bytes: 11 * GB },
    { database: 'postgres', name: 'persons', rows: 310_000, size_bytes: 0.2 * GB },
  ],
  can_send_mail: true,
  places: { database: 'DBIP-City-Lite', made_at: 1_796_092_966, is_built_in: true },
  files_in: 'disk',
})

const job = (id: number, kind: string, change: Partial<Job> = {}): Job => ({
  id,
  kind,
  unique_key: null,
  state: 'failed',
  run_at: ago(30),
  attempt: 10,
  max_attempts: 10,
  last_error: 'The other side did not answer in time.',
  created_at: ago(90),
  finished_at: ago(12),
  ...change,
})

const deletion = (id: number, name: string, change: Partial<Deletion> = {}): Deletion => ({
  id,
  kind: 'project',
  target: String(id),
  name,
  project_ids: [id],
  team_ids: [id],
  requested_by: 1,
  requested_at: ago(60),
  due_at: ago(-23 * 60),
  state: 'waiting',
  started_at: null,
  finished_at: null,
  ...change,
})

export const instance = mockState(() => ({
  status: status(),
  jobs: [
    job(41, 'alerts.send'),
    job(42, 'persons.erase', { state: 'ready', attempt: 0, last_error: null, finished_at: null }),
  ],
  deletions: [deletion(72, 'Old shop'), deletion(71, 'First try', { state: 'done', finished_at: ago(20) })],
}))

export const mock: MockFeature = (world) => {
  const state = instance(world)
  const find = (id: string | undefined) => {
    const found = state.jobs.find((item) => String(item.id) === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  return {
    'GET /api/instance/status': () => state.status,
    'GET /api/instance/deletions': () => ({ results: state.deletions }),
    'POST /api/instance/deletions/:id/cancel': ({ params }) => {
      const found = state.deletions.find((item) => String(item.id) === params.id)
      if (!found) throw fail(404, 'not_found', 'Not found.')
      if (found.state !== 'waiting') throw fail(409, 'conflict', 'The data is already being deleted.')
      return Object.assign(found, { state: 'cancelled', finished_at: ago(0) })
    },
    'GET /api/instance/jobs/counts': () =>
      state.jobs.map(({ kind, state }) => ({ kind, state, jobs: 1, late_seconds: state === 'ready' ? 1800 : null })),
    'GET /api/instance/jobs': ({ query }) => ({
      results: state.jobs.filter(
        (item) => item.state === query.get('state') && (!query.has('kind') || item.kind === query.get('kind')),
      ),
      next: null,
    }),
    'POST /api/instance/jobs/:id/retry': ({ params }) => void Object.assign(find(params.id), { state: 'ready' }),
    'POST /api/instance/jobs/:id/cancel': ({ params }) => void Object.assign(find(params.id), { state: 'failed' }),
  }
}
