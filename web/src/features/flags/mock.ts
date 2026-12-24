import type { QueryNode } from '@/api/query'
import { fail, type MockFeature, page } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Activity, EarlyAccessFeature, FeatureFlag, FlagChange, FlagFilters, ManyChanged, ScheduledChange } from './api'

const robin = { id: 1, first_name: 'Robin', email: 'robin@example.com' }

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
    surveys: [],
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
      assignee: null,
      feature_flag: { id: 23, key: 'new-dashboard', name: '', active: true },
      created_by: robin,
      created_at: '2026-12-01T09:00:00Z',
    },
  ] as EarlyAccessFeature[],
  earlyDeleted: [] as EarlyAccessFeature[],
  /** What other projects have, by project. */
  elsewhere: { 2: ['dark-mode'] } as Record<number, string[]>,
  /** Insights about a flag, by its id. */
  insights: { 22: [{ short_id: 'dark0001', name: 'Who uses dark mode', description: '' }] } as Record<number, { short_id: string; name: string; description: string }[]>,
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

  /** The totals of the calls, and how many people joined an early access feature. */
  const answer = (query: QueryNode) => {
    const { key, property } = (query.values ?? {}) as { key?: string; property?: string }
    if (property?.startsWith('$feature_enrollment/')) return { results: [[3, 1]] }
    if (key === undefined || !String(query.query).includes('$feature_flag_called')) return undefined
    if (key !== 'new-checkout') return { results: [] }
    return {
      columns: ['response', 'calls', 'people'],
      results: ['control', 'short', 'false'].map((response, index) => [response, 900 - index * 200, 400 - index * 90]),
    }
  }
  answerQueries(world, 'flags', { HogQLQuery: answer })

  const listOf = (query: URLSearchParams, name: string) => JSON.parse(query.get(name) ?? '[]') as (string | number)[]
  const matching = (query: URLSearchParams) => {
    const search = (query.get('search') ?? '').toLowerCase()
    const [active, type, runtime, key] = [query.get('active'), query.get('type'), query.get('evaluation_runtime'), query.get('key')]
    const [tags, without, by] = [listOf(query, 'tags'), listOf(query, 'excluded_tags'), listOf(query, 'created_by_id')]
    return state.flags.filter(
      (item) =>
        (item.key.includes(search) || item.name.toLowerCase().includes(search)) &&
        (key === null || item.key.toLowerCase() === key.toLowerCase()) &&
        item.deleted === (query.get('deleted') === 'true') &&
        item.archived === (query.get('archived') === 'true') &&
        (active === null || (active === 'STALE' ? item.status === 'STALE' : String(item.active) === active)) &&
        (type === null ||
          (type === 'remote_config'
            ? item.is_remote_configuration
            : type === 'experiment'
              ? item.experiment_set_metadata.length > 0
              : (type === 'multivariant') === (item.filters?.multivariate != null))) &&
        (tags.length === 0 || tags.some((tag) => item.tags.includes(String(tag)))) &&
        !without.some((tag) => item.tags.includes(String(tag))) &&
        (by.length === 0 || by.includes(item.created_by?.id ?? 0)) &&
        (runtime === null || item.evaluation_runtime === runtime),
    )
  }
  const sorted = (found: FeatureFlag[], order: string) => {
    const name = order.replace('-', '')
    const of = (item: FeatureFlag) => (name === 'created_by' ? item.created_by?.first_name : item[name as 'key']) ?? ''
    return found.toSorted((a, b) => String(of(a)).localeCompare(String(of(b))) * (order.startsWith('-') ? -1 : 1))
  }
  /** Those that need another flag. */
  const dependents = ({ id }: FeatureFlag) =>
    state.flags.filter(
      (item) => !item.deleted && (item.filters?.groups ?? []).some(({ properties }) => properties.some(({ type, key }) => type === 'flag' && key === String(id))),
    )
  const many = (body: Record<string, unknown>, act: (item: FeatureFlag) => void) => {
    const result: ManyChanged = { changed: [], failed: [] }
    for (const id of body.ids as number[]) {
      const item = state.flags.find((one) => one.id === id)
      if (!item) result.failed.push({ id, key: null, reason: 'Not found.' })
      else if (!item.can_edit) result.failed.push({ id, key: item.key, reason: 'You may not edit this flag.' })
      else {
        act(item)
        result.changed.push({ id, key: item.key })
      }
    }
    return result
  }
  const findEarly = (id: string | undefined) => {
    const found = state.early.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }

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
    'GET /api/projects/:team/feature_flags/': ({ query }) => {
      const found = sorted(matching(query), query.get('order') ?? '-created_at')
      const [start, size] = [Number(query.get('offset') ?? 0), Number(query.get('limit') ?? 100)]
      return { count: found.length, next: null, previous: null, results: found.slice(start, start + size) }
    },
    'GET /api/projects/:team/feature_flags/matching_ids/': ({ query }) => {
      const ids = matching(query).map(({ id }) => id)
      return { ids, total: ids.length }
    },
    'GET /api/projects/:team/feature_flags/across_projects/': ({ params, query }) => {
      const own = Number(params.team)
      const keys = listOf(query, 'keys')
      const teams = world.organizations.find(({ teams }) => teams.some(({ id }) => id === own))?.teams ?? []
      const there = teams
        .filter(({ id }) => id !== own)
        .flatMap(({ id: team_id }) =>
          (state.elsewhere[team_id] ?? []).filter((key) => keys.includes(key)).map((key, index) => ({ ...flag(team_id * 100 + index, key, {}), team_id })),
        )
      return {
        projects: teams.toSorted((a, b) => Number(b.id === own) - Number(a.id === own)).map(({ id, name }) => ({ id, name })),
        flags: [...state.flags.filter(({ key, deleted }) => !deleted && keys.includes(key)).map((item) => ({ ...item, team_id: own })), ...there],
      }
    },
    'POST /api/projects/:team/feature_flags/bulk_update_tags/': ({ body }) => {
      const tags = body.tags as string[]
      const { changed: updated, failed: skipped } = many(body, (item) => {
        item.tags =
          body.action === 'set'
            ? tags
            : body.action === 'remove'
              ? item.tags.filter((tag) => !tags.includes(tag))
              : [...new Set([...item.tags, ...tags])]
      })
      return { updated, skipped }
    },
    'POST /api/projects/:team/feature_flags/bulk_archive/': ({ body }) => many(body, (item) => change(item, { active: false, archived: true })),
    'POST /api/projects/:team/feature_flags/bulk_delete/': ({ body }) => {
      const { changed: deleted, failed: errors } = many(body, (item) => change(item, { deleted: true }))
      return { deleted, errors }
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
    'GET /api/projects/:team/feature_flags/:id/dependent_flags/': ({ params }) =>
      dependents(find(params.id)).map(({ id, key, name, active }) => ({ id, key, name, active })),
    'GET /api/projects/:team/feature_flags/:id/related_insights/': ({ params }) =>
      (state.insights[find(params.id).id] ?? []).map((insight) => ({ ...insight, created_at: '2026-12-01T09:00:00Z', updated_at: '2026-12-02T09:00:00Z' })),
    'POST /api/projects/:team/feature_flags/:id/restore_version/': ({ params }) => {
      const target = find(params.id)
      change(target, { filters: { groups: [{ properties: [], rollout_percentage: 10, variant: null }] } })
      return target
    },
    'GET /api/projects/:team/feature_flags/:id/activity/': ({ params }) => {
      const { key, created_at } = find(params.id)
      const results: Activity[] = [
        {
          id: '3',
          user: robin,
          activity: 'updated',
          detail: {
            name: key,
            version: 2,
            changes: [
              {
                field: 'filters',
                before: { groups: [{ properties: [], rollout_percentage: 5, variant: null }] },
                after: { groups: [{ properties: [], rollout_percentage: 10, variant: null }] },
              },
            ],
          },
          created_at: '2026-12-02T09:00:00Z',
        },
        {
          id: '2',
          user: null,
          activity: 'updated',
          detail: { name: key, changes: [{ field: 'active', before: true, after: false }] },
          created_at: '2026-12-01T09:00:00Z',
        },
        { id: '1', user: robin, activity: 'created', detail: { name: key }, created_at },
      ]
      return { results, next: null, previous: null, total_count: 3 }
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
        conditions: (target.filters?.groups ?? []).map((condition, index) => ({
          index,
          reason: isOn && index === 0 ? 'condition_match' : 'no_condition_match',
          condition,
          matches: condition.properties.map(() => isOn && index === 0),
        })),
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
    'GET /api/projects/:team/early_access_feature/:id/': ({ params }) => findEarly(params.id),
    'POST /api/projects/:team/early_access_feature/': ({ body }) => {
      const linked = state.flags.find(({ id }) => id === body.feature_flag_id)
      const key = String(body.name).toLowerCase().replace(/\W+/g, '-')
      if (!linked && state.flags.some((item) => item.key === key)) {
        throw fail(400, 'invalid_input', `A feature flag with the key '${key}' already exists.`, 'name')
      }
      const own = linked ?? flag(100 + state.flags.length, key, { groups: [] })
      if (!linked) state.flags.push(own)
      const created = {
        payload: {},
        assignee: null,
        ...body,
        id: `e0000000-0000-4000-8000-00000000000${state.early.length + 1}`,
        feature_flag: { id: own.id, key: own.key, name: '', active: own.active },
        created_by: robin,
        created_at: new Date().toISOString(),
      } as unknown as EarlyAccessFeature
      state.early.unshift(created)
      return created
    },
    'PATCH /api/projects/:team/early_access_feature/:id/': ({ params, body: { rollout_to_all: _, ...body } }) => {
      const found = findEarly(params.id)
      if (found.stage === 'general-availability' && body.stage !== undefined && body.stage !== found.stage) {
        throw fail(400, 'invalid_input', 'A feature that is generally available stays so.', 'stage')
      }
      return Object.assign(found, body)
    },
    'DELETE /api/projects/:team/early_access_feature/:id/': ({ params }) => {
      state.earlyDeleted.push(findEarly(params.id))
      state.early = state.early.filter(({ id }) => id !== params.id)
    },
    'POST /api/projects/:team/early_access_feature/:id/restore/': ({ params }) => {
      const found = state.earlyDeleted.find(({ id }) => id === params.id)
      if (!found) throw fail(404, 'not_found', 'Not found.')
      state.earlyDeleted = state.earlyDeleted.filter((item) => item !== found)
      state.early.unshift(found)
      return found
    },
  }
}
