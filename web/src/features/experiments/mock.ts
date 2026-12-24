import { fail, type MockFeature, page } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { ComparedVariant, Experiment, Exposures, Finding, Holdout, Metric, MetricResult, SharedMetric, Variant } from './api'

const CREATOR = { id: 1, first_name: 'Ada', email: 'ada@example.com' }

function flag(id: number, key: string, active: boolean, variants: Variant[]): Experiment['feature_flag'] {
  return { id, key, active, filters: { groups: [{ properties: [], rollout_percentage: 100 }], multivariate: { variants } } }
}

const HALVES: Variant[] = [
  { key: 'control', rollout_percentage: 50 },
  { key: 'test', rollout_percentage: 50 },
]

function experiment(fields: Partial<Experiment> & Pick<Experiment, 'id' | 'name' | 'feature_flag'>): Experiment {
  return {
    description: null,
    status: 'draft',
    start_date: null,
    end_date: null,
    feature_flag_key: fields.feature_flag.key,
    holdout: null,
    holdout_id: null,
    exposure_criteria: { filterTestAccounts: true },
    metrics: [],
    metrics_secondary: [],
    saved_metrics: [],
    stats_config: { method: 'bayesian' },
    excluded_variants: [],
    running_time_calculation: {},
    only_count_matured_users: false,
    primary_metrics_ordered_uuids: null,
    secondary_metrics_ordered_uuids: null,
    parameters: {},
    tags: [],
    notify_user_ids: [],
    can_freeze_exposure: fields.status === 'running',
    conclusion: null,
    conclusion_comment: null,
    archived: false,
    version: 0,
    created_by: CREATOR,
    created_at: '2026-12-01T09:00:00Z',
    ...fields,
  }
}

const PURCHASE: Metric = {
  kind: 'ExperimentMetric',
  metric_type: 'funnel',
  uuid: 'm-1',
  name: 'Order placed',
  goal: 'increase',
  series: [
    { kind: 'EventsNode', event: 'added to cart' },
    { kind: 'EventsNode', event: 'order placed' },
  ],
}
const REVENUE: Metric = {
  kind: 'ExperimentMetric',
  metric_type: 'mean',
  uuid: 'm-2',
  source: { kind: 'EventsNode', event: 'order placed', math: 'sum', math_property: 'amount' },
}

/** Tests can look at this and change it. */
export const experiments = mockState(() => ({
  findings: [] as Finding[],
  /** What was deleted, and can come back. */
  deleted: [] as Experiment[],
  /** Metrics whose days have been calculated. */
  calculated: [] as unknown[],
  items: [
    experiment({
      id: 1,
      name: 'Green button',
      description: 'A green button gets more orders.',
      status: 'running',
      start_date: '2026-12-10T09:00:00Z',
      feature_flag: flag(41, 'green-button', true, HALVES),
      metrics: [PURCHASE],
      metrics_secondary: [REVENUE],
      tags: ['shop'],
      version: 3,
    }),
    experiment({ id: 2, name: 'Short form', feature_flag: flag(42, 'short-form', false, HALVES) }),
    experiment({
      id: 3,
      name: 'Old banner',
      status: 'stopped',
      start_date: '2026-10-01T09:00:00Z',
      end_date: '2026-11-01T09:00:00Z',
      conclusion: 'lost',
      archived: true,
      feature_flag: flag(43, 'old-banner', true, HALVES),
    }),
  ],
  shared: [
    { id: 5, name: 'Revenue', description: 'All orders', query: REVENUE, tags: ['money'], created_by: CREATOR, linked_experiments: [], created_at: '2026-12-01T09:00:00Z' },
  ] as SharedMetric[],
  holdouts: [
    { id: 6, name: 'Everybody else', description: null, filters: [{ rollout_percentage: 5 }], created_at: '2026-12-01T09:00:00Z' },
  ] as Holdout[],
}))

function result(metric: Metric, method: 'bayesian' | 'frequentist'): MetricResult {
  const isFunnel = metric.metric_type === 'funnel'
  const baseline = { key: 'control', number_of_samples: 1520, sum: isFunnel ? 182 : 9120, sum_squares: isFunnel ? 182 : 310_000 }
  const certainty: Partial<ComparedVariant> =
    method === 'frequentist' ? { p_value: 0.0123, confidence_interval: [0.05, 0.37] } : { chance_to_win: 0.9936, credible_interval: [0.05, 0.37] }
  const variant = isFunnel
    ? { sum: 221, sum_squares: 221, significant: true, ...certainty }
    : { sum: 9200, sum_squares: 320_000, validation_failures: ['not-enough-metric-data'] }
  return { baseline, variant_results: [{ key: 'test', number_of_samples: 1525, method, ...variant }] }
}

function withParts(metric: Metric, whole: MetricResult): MetricResult {
  if (!metric.breakdownFilter) return whole
  const { baseline, variant_results: variants } = whole
  return { ...whole, breakdown_results: [{ breakdown_value: ['Chrome'], baseline, variants }] }
}

const DAYS = Array.from({ length: 13 }, (_, day) => `2026-12-${10 + day}`)
const EXPOSURES: Exposures = {
  timeseries: ['control', 'test'].map((variant, place) => ({
    variant,
    days: DAYS,
    exposure_counts: DAYS.map((_, day) => (day + 1) * 116 + place * 5),
  })),
  total_exposures: { control: 1520, test: 1525, $multiple: 4 },
  sample_ratio_mismatch: { expected: { control: 1522.5, test: 1522.5 }, p_value: 0.93 },
  health_findings: [],
}

export const mock: MockFeature = (world) => {
  const state = experiments(world)
  const find = (id: string | undefined) => {
    const found = state.items.find((item) => item.id === Number(id))
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  type Links = { id: number; metadata: { type: 'primary' | 'secondary' } }[]
  const link = (item: Experiment, links: Links) => {
    item.saved_metrics = links.flatMap(({ id, metadata }) => {
      const metric = state.shared.find((shared) => shared.id === id)
      return metric ? [{ id: id * 10, saved_metric: id, name: metric.name, query: metric.query, metadata }] : []
    })
  }
  answerQueries(world, 'experiments', {
    ExperimentQuery: ({ experiment_id: id, metric }) => ({
      results: withParts(metric as Metric, result(metric as Metric, find(String(id)).stats_config.method ?? 'bayesian')),
    }),
    ExperimentExposureQuery: () => ({ results: EXPOSURES }),
  })
  const isIn = (text: string | null, has: (value: unknown) => boolean) => {
    const wanted: unknown = JSON.parse(text ?? 'null')
    return wanted === null || (Array.isArray(wanted) ? wanted.some(has) : has(wanted))
  }
  const matching = (query: URLSearchParams) =>
    state.items.filter(
      (item) =>
        item.archived === (query.get('archived') === 'true') &&
        [null, item.status].includes(query.get('status') as Experiment['status'] | null) &&
        [null, String(item.feature_flag.id)].includes(query.get('feature_flag_id')) &&
        isIn(query.get('created_by_id'), (id) => id === item.created_by?.id) &&
        isIn(query.get('tags'), (tag) => item.tags.includes(String(tag))) &&
        (query.get('excluded_tags') === null || !isIn(query.get('excluded_tags'), (tag) => item.tags.includes(String(tag)))) &&
        `${item.name} ${item.feature_flag_key}`.toLowerCase().includes((query.get('search') ?? '').toLowerCase()),
    )
  const act = (change: (item: Experiment, body: Record<string, unknown>) => void) => ({
    params,
    body,
  }: {
    params: Record<string, string>
    body: Record<string, unknown>
  }) => {
    const item = find(params.id)
    change(item, body)
    item.version += 1
    return item
  }
  const end = (item: Experiment, body: Record<string, unknown>) => {
    Object.assign(item, { status: 'stopped', end_date: item.end_date ?? '2026-12-22T09:00:00Z' })
    Object.assign(item, { conclusion: body.conclusion ?? null, conclusion_comment: body.conclusion_comment ?? null })
  }
  const patch = act(
    (item, { saved_metrics_ids: links, feature_flag: config, version, original_experiment: _loaded, update_feature_flag_params: _alsoFlag, ...body }) => {
      if (version !== undefined && version !== item.version) {
        throw fail(409, 'conflict', 'This experiment changed since you started editing it.')
      }
      if (body.deleted) state.deleted.push(...state.items.splice(state.items.indexOf(item), 1))
      Object.assign(item, body)
      if (config) Object.assign(item.feature_flag, config)
      if ('holdout_id' in body) item.holdout = state.holdouts.find(({ id }) => id === body.holdout_id) ?? null
      if (links) link(item, links as Links)
    },
  )
  return {
    'GET /api/projects/:team/experiments/': ({ query }) => page(matching(query)),
    'GET /api/projects/:team/experiments/matching_ids/': ({ query }) => {
      const ids = matching(query).map(({ id }) => id)
      return { ids, total: ids.length }
    },
    'GET /api/projects/:team/experiments/stats/': () => ({
      launched_last_30d: 4,
      launched_previous_30d: 2,
      percent_change: 100,
      active_experiments: 1,
      completed_last_30d: 0,
    }),
    'POST /api/projects/:team/experiments/bulk_update_tags/': ({ body }) => {
      const { ids, action, tags } = body as { ids: number[]; action: string; tags: string[] }
      const updated = state.items.filter(({ id }) => ids.includes(id))
      for (const item of updated) {
        const others = item.tags.filter((tag) => !tags.includes(tag))
        item.tags = action === 'set' ? tags : action === 'add' ? [...others, ...tags] : others
      }
      return { updated: updated.map(({ id, tags: now }) => ({ id, tags: now })), skipped: [] }
    },
    'POST /api/projects/:team/experiments/': ({ body }) => {
      const key = String(body.feature_flag_key)
      if (key === 'taken') throw fail(400, 'invalid_input', 'Feature flag must have at least 2 variants', 'feature_flag_key')
      const config = body.feature_flag as { filters: Experiment['feature_flag']['filters'] } | undefined
      const id = 100 + state.items.length
      const made = experiment({
        id,
        name: String(body.name),
        description: String(body.description),
        feature_flag: config ? { id, key, active: false, filters: config.filters } : flag(id, key, false, HALVES),
        metrics: (body.metrics ?? []) as Metric[],
        metrics_secondary: (body.metrics_secondary ?? []) as Metric[],
      })
      link(made, (body.saved_metrics_ids ?? []) as Links)
      state.items.push(made)
      return Response.json(made, { status: 201 })
    },
    'GET /api/projects/:team/experiments/:id/': ({ params }) => find(params.id),
    'GET /api/projects/:team/experiments/:id/health/': () => ({ findings: state.findings }),
    'GET /api/projects/:team/experiments/:id/timeseries_results/': ({ query }) => {
      const isThere = state.calculated.includes(query.get('metric_uuid'))
      return {
        status: isThere ? 'completed' : 'pending',
        timeseries: Object.fromEntries(DAYS.map((day) => [day, isThere ? result(PURCHASE, 'bayesian') : null])),
        errors: null,
        computed_at: null,
        recalculation_status: null,
      }
    },
    'POST /api/projects/:team/experiments/:id/recalculate_timeseries/': ({ body }) => {
      state.calculated.push((body.metric as Metric).uuid)
      return Response.json({ status: 'pending' }, { status: 201 })
    },
    'POST /api/projects/:team/experiments/calculate_running_time/': () => ({
      baseline_value: 0.12,
      recommended_sample_size: 23_467,
      recommended_running_time_days: 101,
    }),
    'POST /api/projects/:team/experiments/:id/freeze_exposure/': act((item) => void Object.assign(item, { status: 'exposure_frozen', can_freeze_exposure: false })),
    'POST /api/projects/:team/experiments/:id/unfreeze_exposure/': act((item) => void Object.assign(item, { status: 'running', can_freeze_exposure: true })),
    'PATCH /api/projects/:team/experiments/:id/': (request) => {
      const { params, body } = request
      const gone = state.deleted.find(({ id }) => id === Number(params.id))
      if (body.deleted === false && gone) {
        state.deleted = state.deleted.filter((item) => item !== gone)
        state.items.push(gone)
        return gone
      }
      return patch(request)
    },
    'POST /api/projects/:team/experiments/:id/launch/': act((item) => {
      Object.assign(item, { status: 'running', start_date: '2026-12-20T09:00:00Z' })
      item.feature_flag.active = true
    }),
    'POST /api/projects/:team/experiments/:id/pause/': act((item) => {
      item.status = 'paused'
      item.feature_flag.active = false
    }),
    'POST /api/projects/:team/experiments/:id/resume/': act((item) => {
      item.status = 'running'
      item.feature_flag.active = true
    }),
    'POST /api/projects/:team/experiments/:id/end/': act(end),
    'POST /api/projects/:team/experiments/:id/ship_variant/': act(end),
    'POST /api/projects/:team/experiments/:id/archive/': act((item) => void (item.archived = true)),
    'POST /api/projects/:team/experiments/:id/unarchive/': act((item) => void (item.archived = false)),
    'POST /api/projects/:team/experiments/:id/reset/': act((item) => {
      Object.assign(item, { status: 'draft', start_date: null, end_date: null, conclusion: null })
    }),
    'POST /api/projects/:team/experiments/:id/duplicate/': ({ params, body }) => {
      const source = find(params.id)
      const id = 100 + state.items.length
      const key = String(body.feature_flag_key)
      const copy = experiment({ id, name: String(body.name), metrics: source.metrics, feature_flag: { ...source.feature_flag, id, key, active: false } })
      state.items.push(copy)
      return Response.json(copy, { status: 201 })
    },
    'POST /api/projects/:team/experiments/:id/copy_to_project/': ({ params, body }) => {
      const source = find(params.id)
      return Response.json(experiment({ id: 900, name: String(body.name), feature_flag: source.feature_flag }), { status: 201 })
    },
    'GET /api/projects/:team/experiment_saved_metrics/': () => page(state.shared),
    'GET /api/projects/:team/experiment_saved_metrics/:id/': ({ params }) => {
      const found = state.shared.find(({ id }) => id === Number(params.id))
      if (!found) throw fail(404, 'not_found', 'Not found.')
      return found
    },
    'POST /api/projects/:team/experiment_saved_metrics/': ({ body }) => {
      if (state.shared.some(({ name }) => name === body.name)) {
        throw fail(400, 'invalid_input', 'A shared metric with this name already exists.', 'name')
      }
      const metric = { description: null, tags: [], created_by: CREATOR, ...body, id: 50 + state.shared.length, linked_experiments: [], created_at: '2026-12-20T09:00:00Z' } as unknown as SharedMetric
      state.shared.push(metric)
      return Response.json(metric, { status: 201 })
    },
    'PATCH /api/projects/:team/experiment_saved_metrics/:id/': ({ params, body }) =>
      Object.assign(state.shared.find(({ id }) => id === Number(params.id)) ?? {}, body),
    'DELETE /api/projects/:team/experiment_saved_metrics/:id/': ({ params }) => {
      state.shared = state.shared.filter(({ id }) => id !== Number(params.id))
    },
    'GET /api/projects/:team/experiment_holdouts/': () => page(state.holdouts),
    'POST /api/projects/:team/experiment_holdouts/': ({ body }) => {
      const holdout = { ...body, id: 60 + state.holdouts.length, created_at: '2026-12-20T09:00:00Z' } as unknown as Holdout
      state.holdouts.push(holdout)
      return Response.json(holdout, { status: 201 })
    },
    'PATCH /api/projects/:team/experiment_holdouts/:id/': ({ params, body }) =>
      Object.assign(state.holdouts.find(({ id }) => id === Number(params.id)) ?? {}, body),
    'DELETE /api/projects/:team/experiment_holdouts/:id/': ({ params }) => {
      state.holdouts = state.holdouts.filter(({ id }) => id !== Number(params.id))
    },
  }
}
