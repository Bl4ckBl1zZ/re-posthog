import type { QueryNode } from '@/api/query'
import { cursorPage, fail, type MockFeature, page } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Activity, EarlyAccessFeature, FeatureFlag, FlagChange, FlagFilters, ScheduledChange } from './api'

const robin = { first_name: 'Robin', email: 'robin@example.com' }

function flag(id: number, key: string, filters: FlagFilters, rest: Partial<FeatureFlag> = {}): FeatureFlag {
  return {
    id,
    key,
    name: '',
    filters,
    broken: false,
    active: true,
    archived: false,
    deleted: false,
    version: 1,
    created_by: robin,
    created_at: '2026-11-02T09:00:00Z',
    updated_at: '2026-12-01T09:00:00Z',
    ensure_experience_continuity: false,
    evaluation_runtime: 'all',
    bucketing_identifier: 'distinct_id',
    tags: [],
    is_remote_configuration: false,
    has_encrypted_payloads: false,
    status: 'ACTIVE',
    can_edit: true,
    experiment_set_metadata: [],
    features: [],
    ...rest,
  }
}

/** Tests can look at this and change it. */
export const flags = mockState(() => ({
  flags: [
    flag(
      21,
      'new-checkout',
      {
        groups: [
          {
            properties: [{ type: 'person', key: 'plan', operator: 'exact', value: ['team', 'business'] }],
            rollout_percentage: 50,
            variant: null,
          },
          {
            properties: [{ type: 'cohort', key: 'id', operator: 'in', value: 11, cohort_name: 'Paying customers' }],
            rollout_percentage: 100,
            variant: 'short',
          },
        ],
        multivariate: {
          variants: [
            { key: 'control', name: 'As before', rollout_percentage: 50 },
            { key: 'short', name: 'One page', rollout_percentage: 50 },
          ],
        },
        payloads: { short: '{"steps": 1}' },
      },
      { name: 'Checkout on one page', tags: ['checkout', 'web'], version: 4 },
    ),
    flag(22, 'dark-mode', { groups: [{ properties: [], rollout_percentage: 100, variant: null }] }, { status: 'STALE' }),
    flag(
      23,
      'new-dashboard',
      { groups: [{ properties: [], rollout_percentage: 0, variant: null }], feature_enrollment: true },
      { features: [{ id: 'e0000000-0000-4000-8000-000000000001', name: 'New dashboard', stage: 'beta' }] },
    ),
    flag(
      24,
      'company-reports',
      {
        aggregation_group_type_index: 0,
        groups: [
          {
            properties: [{ type: 'group', group_type_index: 0, key: 'industry', operator: 'icontains', value: 'retail' }],
            rollout_percentage: 100,
            variant: null,
          },
        ],
      },
      { active: false },
    ),
    flag(
      25,
      'shipping-prices',
      { groups: [{ properties: [], rollout_percentage: 100, variant: null }], payloads: { true: '{"express": 9.9}' } },
      { is_remote_configuration: true, evaluation_runtime: 'server' },
    ),
    { ...flag(26, 'old-import', {}), filters: null, broken: true },
  ] as FeatureFlag[],
  schedule: [
    {
      id: 1,
      record_id: '21',
      payload: { operation: 'update_status', value: false },
      scheduled_at: '2027-01-04T08:00:00Z',
      executed_at: null,
      failure_reason: null,
      created_by: robin,
      is_recurring: true,
      recurrence_interval: 'weekly',
      cron_expression: null,
      timezone: 'Europe/Berlin',
      end_date: '2027-06-30T08:00:00Z',
      last_executed_at: null,
    },
  ] as ScheduledChange[],
  early: [
    {
      id: 'e0000000-0000-4000-8000-000000000001',
      name: 'New dashboard',
      description: 'Everything on one page.',
      stage: 'beta',
      documentation_url: '',
      image_url: '',
      payload: {},
      feature_flag: { id: 23, key: 'new-dashboard', name: '', active: true },
      created_by: robin,
      created_at: '2026-12-01T09:00:00Z',
    },
  ] as EarlyAccessFeature[],
}))

export const mock: MockFeature = (world) => {
  const state = flags(world)
  const find = (id: string | undefined) => {
    const found = state.flags.find((item) => String(item.id) === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const checkKey = (key: unknown, id?: number) => {
    if (state.flags.some((item) => item.key === key && item.id !== id && !item.deleted)) {
      throw fail(400, 'unique', 'There is already a feature flag with this key.', 'key')
    }
  }
  const change = (target: FeatureFlag, { filters, original_flag: _, version: __, ...rest }: FlagChange) => {
    Object.assign(target, rest, { version: target.version + 1, updated_at: new Date().toISOString() })
    if (filters) Object.assign(target, { filters: { ...target.filters, ...filters }, broken: false })
  }

  const answer = (query: QueryNode) => {
    const { key, days } = (query.values ?? {}) as { key?: string; days?: number }
    if (days === undefined) return undefined
    if (key !== 'new-checkout') return { results: [] }
    const start = Date.now() - days * 86_400_000
    const responses = ['control', 'short', 'false']
    return {
      columns: ['day', 'response', 'calls', 'people'],
      results: [
        ...responses.map((response, index) => [null, response, 900 - index * 200, 400 - index * 90]),
        ...Array.from({ length: days + 1 }, (_, day) =>
          responses.map((response, index) => [
            new Date(start + day * 86_400_000).toISOString().slice(0, 10),
            response,
            40 - index * 9 + ((day * 7) % 11),
            20,
          ]),
        ).flat(),
      ],
    }
  }
  answerQueries(world, 'flags', { HogQLQuery: answer })

  return {
    // Before those with `:id`, which would take it.
    'GET /api/projects/:team/feature_flags/evaluation_reasons/': () => ({
      'new-checkout': {
        value: 'test',
        evaluation: { reason: 'condition_match', condition_index: 0, description: 'Matched condition set 1' },
      },
      'old-menu': {
        value: false,
        evaluation: { reason: 'no_condition_match', condition_index: null, description: null },
      },
    }),
    'GET /api/projects/:team/feature_flags/': (request) => {
      const { query } = request
      const search = (query.get('search') ?? '').toLowerCase()
      const [active, type] = [query.get('active'), query.get('type')]
      const [tag] = JSON.parse(query.get('tags') ?? '[]') as string[]
      const found = state.flags.filter(
        (item) =>
          (item.key.includes(search) || item.name.toLowerCase().includes(search)) &&
          item.deleted === (query.get('deleted') === 'true') &&
          item.archived === (query.get('archived') === 'true') &&
          (active === null || (active === 'STALE' ? item.status === 'STALE' : String(item.active) === active)) &&
          (type === null ||
            (type === 'remote_config'
              ? item.is_remote_configuration
              : (type === 'multivariant') === (item.filters?.multivariate != null))) &&
          (tag === undefined || item.tags.includes(tag)),
      )
      return cursorPage(request, found, 100)
    },
    'POST /api/projects/:team/feature_flags/': ({ body }) => {
      checkKey(body.key)
      const created = flag(Math.max(...state.flags.map(({ id }) => id)) + 1, '', {}, body)
      state.flags.push(created)
      return created
    },
    'POST /api/projects/:team/feature_flags/user_blast_radius/': ({ body }) => {
      const { properties } = body.condition as { properties: unknown[] }
      return { affected: properties.length === 0 ? 1240 : 310, total: 1240 }
    },
    'GET /api/projects/:team/feature_flags/:id/': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/feature_flags/:id/': ({ params, body }) => {
      const target = find(params.id)
      if (body.key !== undefined) checkKey(body.key, target.id)
      change(target, body)
      return target
    },
    'GET /api/projects/:team/feature_flags/:id/activity/': ({ params }) => {
      const { key, created_at } = find(params.id)
      const results: Activity[] = [
        {
          id: '2',
          user: null,
          activity: 'updated',
          detail: { name: key, changes: [{ field: 'active' }] },
          created_at: '2026-12-01T09:00:00Z',
        },
        { id: '1', user: robin, activity: 'created', detail: { name: key }, created_at },
      ]
      return { results, next: null, previous: null, total_count: 2 }
    },
    'POST /api/projects/:team/feature_flags/:id/copy/': ({ params, body }) => ({
      success: (body.target_project_ids as number[]).map((team_id) => ({
        ...find(params.id),
        team_id,
        updated_existing: false,
        flag_dependency_warnings: [],
      })),
      failed: [],
    }),
    'POST /api/projects/:team/feature_flags/:id/test_evaluation/': ({ params, body }) => {
      const target = find(params.id)
      const isOn = body.distinct_id === 'kim'
      return {
        flag_key: target.key,
        result: isOn ? (target.filters?.multivariate?.variants[1]?.key ?? true) : false,
        reason: isOn ? 'condition_match' : 'no_condition_match',
        reason_description: isOn ? 'Matched condition set 1' : 'No matching condition set',
        condition_index: isOn ? 0 : null,
        payload: null,
        person_properties: isOn ? { plan: 'team' } : {},
        evaluation_distinct_id: body.distinct_id,
      }
    },
    'GET /api/projects/:team/scheduled_changes/': ({ query }) =>
      page(state.schedule.filter((item) => item.record_id === query.get('record_id'))),
    'POST /api/projects/:team/scheduled_changes/': ({ body }) => {
      const added = {
        is_recurring: false,
        recurrence_interval: null,
        cron_expression: null,
        timezone: 'UTC',
        end_date: null,
        last_executed_at: null,
        ...body,
        id: state.schedule.length + 1,
        executed_at: null,
        failure_reason: null,
        created_by: robin,
      } as unknown as ScheduledChange
      state.schedule.push(added)
      return added
    },
    'PATCH /api/projects/:team/scheduled_changes/:id/': ({ params, body }) => {
      const found = state.schedule.find(({ id }) => String(id) === params.id)
      if (!found) throw fail(404, 'not_found', 'Not found.')
      return Object.assign(found, body)
    },
    'DELETE /api/projects/:team/scheduled_changes/:id/': ({ params }) => {
      state.schedule = state.schedule.filter(({ id }) => String(id) !== params.id)
    },
    'GET /api/projects/:team/early_access_feature/': ({ query }) =>
      page(state.early.filter(({ name }) => name.toLowerCase().includes((query.get('search') ?? '').toLowerCase()))),
    'POST /api/projects/:team/early_access_feature/': ({ body }) => {
      const key = String(body.name).toLowerCase().replace(/\W+/g, '-')
      if (state.flags.some((item) => item.key === key)) {
        throw fail(400, 'invalid_input', `A feature flag with the key '${key}' already exists.`, 'name')
      }
      const own = flag(100 + state.flags.length, key, { groups: [] })
      state.flags.push(own)
      const created = {
        payload: {},
        ...body,
        id: `e0000000-0000-4000-8000-00000000000${state.early.length + 1}`,
        feature_flag: { id: own.id, key, name: '', active: true },
        created_by: robin,
        created_at: new Date().toISOString(),
      } as unknown as EarlyAccessFeature
      state.early.unshift(created)
      return created
    },
    'PATCH /api/projects/:team/early_access_feature/:id/': ({ params, body }) => {
      const found = state.early.find(({ id }) => id === params.id)
      if (!found) throw fail(404, 'not_found', 'Not found.')
      return Object.assign(found, body)
    },
    'DELETE /api/projects/:team/early_access_feature/:id/': ({ params }) => {
      state.early = state.early.filter(({ id }) => id !== params.id)
    },
  }
}
