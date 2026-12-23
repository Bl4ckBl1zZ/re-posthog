import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { ActionsNode, EventsNode } from '@/components/series/series'

export type Node = EventsNode | ActionsNode
export type TimeUnit = 'minute' | 'hour' | 'day' | 'week'

export interface Breakdown {
  property: string
  type: 'event' | 'person' | 'group'
  group_type_index?: number
}

interface MetricBase {
  kind: 'ExperimentMetric'
  uuid?: string
  name?: string
  goal?: 'increase' | 'decrease'
  conversion_window?: number
  conversion_window_unit?: TimeUnit
  breakdownFilter?: { breakdowns?: Breakdown[] }
  /** What it was before the move from PostHog, if it had to be converted. */
  converted_from?: unknown
}

export interface MeanMetric extends MetricBase {
  metric_type: 'mean'
  source: Node
  upper_bound_percentile?: number
  threshold?: number
}

export interface FunnelMetric extends MetricBase {
  metric_type: 'funnel'
  series: Node[]
  funnel_order_type?: 'ordered' | 'strict' | 'unordered'
}

export interface RatioMetric extends MetricBase {
  metric_type: 'ratio'
  numerator: Node
  denominator: Node
}

export interface RetentionMetric extends MetricBase {
  metric_type: 'retention'
  start_event: Node | { kind: 'ExperimentExposureNode' }
  completion_event: Node
  retention_window_start: number
  retention_window_end: number
  retention_window_unit: TimeUnit
  start_handling?: 'first_seen' | 'last_seen'
}

export interface QuantileMetric extends MetricBase {
  metric_type: 'quantile'
  source: Node
  quantile: number
}

export type Metric = MeanMetric | FunnelMetric | RatioMetric | RetentionMetric | QuantileMetric

/** Kinds of the first versions of PostHog. They come with a move from there, and give no results. */
export interface OldMetric {
  kind: 'ExperimentTrendsQuery' | 'ExperimentFunnelsQuery'
  uuid?: string
  name?: string
  goal?: 'increase' | 'decrease'
  count_query?: { series?: Node[] }
  funnels_query?: { series?: Node[] }
}
export type AnyMetric = Metric | OldMetric

export interface Variant {
  key: string
  name?: string | null
  rollout_percentage: number
}

export interface ExposureCriteria {
  filterTestAccounts?: boolean
  multiple_variant_handling?: 'exclude' | 'first_seen'
  exposure_config?: { kind: string; event?: string; id?: number; properties?: unknown[] } | null
  activation_config?: unknown
}

export interface StatsConfig {
  method?: 'bayesian' | 'frequentist'
  baseline_variant_key?: string
  bayesian?: { ci_level?: number }
  frequentist?: { alpha?: number; sequential_testing_enabled?: boolean }
  cuped?: { enabled?: boolean; lookback_days?: number }
}

export type Conclusion = 'won' | 'lost' | 'inconclusive' | 'stopped_early' | 'invalid'
export type Status = 'draft' | 'running' | 'paused' | 'exposure_frozen' | 'stopped'
export type Role = 'primary' | 'secondary'

export interface SharedLink {
  id: number
  saved_metric: number
  name: string
  metadata: { type: Role }
  query: AnyMetric
}

export interface Holdout {
  id: number
  name: string
  description: string | null
  filters: { rollout_percentage: number; properties?: unknown[] }[]
  created_at: string
}

export interface SharedMetric {
  id: number
  name: string
  description: string | null
  query: AnyMetric
  linked_experiments: { id: number; name: string; is_running: boolean }[]
  created_at: string
}

export interface Experiment {
  id: number
  name: string
  description: string | null
  status: Status
  start_date: string | null
  end_date: string | null
  feature_flag_key: string
  feature_flag: {
    id: number
    key: string
    active: boolean
    filters: {
      groups: { rollout_percentage?: number | null }[]
      multivariate?: { variants: Variant[] } | null
    }
  }
  holdout: Holdout | null
  holdout_id: number | null
  exposure_criteria: ExposureCriteria
  metrics: AnyMetric[]
  metrics_secondary: AnyMetric[]
  saved_metrics: SharedLink[]
  stats_config: StatsConfig
  excluded_variants: string[]
  running_time_calculation: { minimum_detectable_effect?: number; exposure_estimate_config?: unknown }
  can_freeze_exposure: boolean
  conclusion: Conclusion | null
  conclusion_comment: string | null
  archived: boolean
  version: number
  created_by: { first_name: string; email: string } | null
  created_at: string
}

export const variantsOf = ({ feature_flag: flag }: Experiment) => flag.filters.multivariate?.variants ?? []

export interface VariantResult {
  key: string
  number_of_samples: number
  sum: number
  sum_squares: number
  denominator_sum?: number
  denominator_sum_squares?: number
  numerator_denominator_sum_product?: number
  /** The first one is the quantile itself. */
  quantile_grid?: number[]
  step_counts?: number[]
  validation_failures?: string[]
}

export interface ComparedVariant extends VariantResult {
  method: 'bayesian' | 'frequentist'
  significant?: boolean
  chance_to_win?: number
  credible_interval?: [number, number]
  p_value?: number
  confidence_interval?: [number, number]
}

export interface MetricResult {
  baseline: VariantResult
  variant_results: ComparedVariant[]
  breakdown_results?: { breakdown_value: string[]; baseline: VariantResult; variants: ComparedVariant[] }[]
}

export interface Finding {
  code: string
  severity: 'critical' | 'warning' | 'info'
  title: string
  detail: string
}

/** Results with all data up to the end of each day. */
export interface Timeseries {
  status: 'pending' | 'partial' | 'completed' | 'failed'
  timeseries: Record<string, MetricResult | null>
  errors: Record<string, string> | null
  computed_at: string | null
  recalculation_status: 'pending' | 'in_progress' | null
}

export interface Estimate {
  baseline_value: number | null
  recommended_sample_size: number | null
  recommended_running_time_days: number | null
}

export interface Plan {
  metric_type: 'funnel' | 'mean_count' | 'mean_sum_or_avg' | 'ratio' | 'retention'
  minimum_detectable_effect: number
  number_of_variants: number
  exposure_rate_per_day?: number
  baseline_value?: number
  baseline_stats?: VariantResult
}

export interface Exposures {
  timeseries: { variant: string; days: string[]; exposure_counts: number[] }[]
  total_exposures: Record<string, number>
  sample_ratio_mismatch: { expected: Record<string, number>; p_value: number } | null
  health_findings: Finding[]
}

const path = (teamId: number, rest = '') => projectPath(teamId, `experiments/${rest}`)
const listKey = (teamId: number) => ['experiments', teamId] as const
export const keys = {
  all: listKey,
  shared: (teamId: number) => ['experiment-metrics', teamId] as const,
  holdouts: (teamId: number) => ['experiment-holdouts', teamId] as const,
}

export interface ListFilter {
  archived: boolean
  status?: Status | undefined
  search?: string | undefined
  created_by_id?: number
  /** A field, with `-` for the reverse. */
  order?: string
  limit?: number
}

export const experimentsQuery = (teamId: number, filter: ListFilter) =>
  queryOptions({
    queryKey: [...listKey(teamId), 'list', filter],
    queryFn: ({ signal }) =>
      request<Page<Experiment>>('GET', path(teamId), { signal, query: { limit: 500, ...filter } }),
  })

export const experimentQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: [...listKey(teamId), id],
    queryFn: ({ signal }) => request<Experiment>('GET', path(teamId, `${id}/`), { signal }),
  })

export interface NewExperiment {
  name: string
  description: string
  feature_flag_key: string
  feature_flag: { filters: { multivariate: { variants: Variant[] }; groups: { rollout_percentage: number }[] } }
}

export interface ExperimentChange {
  name?: string
  description?: string
  metrics?: AnyMetric[]
  metrics_secondary?: AnyMetric[]
  saved_metrics_ids?: { id: number; metadata: { type: Role } }[]
  exposure_criteria?: ExposureCriteria
  stats_config?: StatsConfig
  excluded_variants?: string[]
  holdout_id?: number | null
  feature_flag?: NewExperiment['feature_flag']
  running_time_calculation?: Experiment['running_time_calculation']
}

export const createExperiment = (teamId: number, body: NewExperiment) =>
  request<Experiment>('POST', path(teamId), { body })

/** If somebody else changed it since `loaded`, the server puts both changes together where it can. */
export const updateExperiment = (teamId: number, loaded: Experiment, change: ExperimentChange) => {
  const links = loaded.saved_metrics.map(({ saved_metric: id, metadata }) => ({ id, metadata }))
  return request<Experiment>('PATCH', path(teamId, `${loaded.id}/`), {
    body: {
      ...change,
      version: loaded.version,
      original_experiment: { ...loaded, saved_metrics_ids: links },
      allow_unknown_events: true,
    },
  })
}

export const deleteExperiment = (teamId: number, id: number) =>
  request<Experiment>('PATCH', path(teamId, `${id}/`), { body: { deleted: true } })

export type Action =
  | { action: 'launch' | 'pause' | 'resume' | 'reset' | 'unarchive' | 'freeze_exposure' | 'unfreeze_exposure' }
  | { action: 'archive'; body: { disable_feature_flag: boolean } }
  | { action: 'end'; body: { conclusion: Conclusion | null; conclusion_comment: string } }
  | {
      action: 'ship_variant'
      body: { variant_key: string; release_to_everyone: boolean; conclusion: Conclusion | null; conclusion_comment: string }
    }
  | { action: 'duplicate'; body: { name: string; feature_flag_key: string } }

export const actOn = (teamId: number, id: number, action: Action) =>
  request<Experiment>('POST', path(teamId, `${id}/${action.action}/`), { body: 'body' in action ? action.body : {} })

export const sharedMetricsQuery = (teamId: number) =>
  queryOptions({
    queryKey: keys.shared(teamId),
    queryFn: ({ signal }) =>
      request<Page<SharedMetric>>('GET', projectPath(teamId, 'experiment_saved_metrics/'), { signal, query: { limit: 500 } }),
  })

export const saveSharedMetric = (teamId: number, id: number | null, body: { name: string; description: string; query: Metric }) =>
  request<SharedMetric>(id === null ? 'POST' : 'PATCH', projectPath(teamId, `experiment_saved_metrics/${id === null ? '' : `${id}/`}`), { body })

export const deleteSharedMetric = (teamId: number, id: number) =>
  request<void>('DELETE', projectPath(teamId, `experiment_saved_metrics/${id}/`))

export const holdoutsQuery = (teamId: number) =>
  queryOptions({
    queryKey: keys.holdouts(teamId),
    queryFn: ({ signal }) =>
      request<Page<Holdout>>('GET', projectPath(teamId, 'experiment_holdouts/'), { signal, query: { limit: 500 } }),
  })

export const saveHoldout = (teamId: number, id: number | null, body: { name: string; description: string; share: number }) =>
  request<Holdout>(id === null ? 'POST' : 'PATCH', projectPath(teamId, `experiment_holdouts/${id === null ? '' : `${id}/`}`), {
    body: {
      name: body.name,
      description: body.description,
      filters: [{ properties: [], rollout_percentage: body.share }],
    },
  })

export const deleteHoldout = (teamId: number, id: number) =>
  request<void>('DELETE', projectPath(teamId, `experiment_holdouts/${id}/`))

export const healthQuery = (teamId: number, { id, version }: Experiment) =>
  queryOptions({
    queryKey: [...listKey(teamId), id, 'health', version],
    queryFn: ({ signal }) => request<{ findings: Finding[] }>('GET', path(teamId, `${id}/health/`), { signal }),
    // Events that were missing may arrive while somebody waits for them.
    refetchInterval: ({ state }) => (state.data?.findings.length ? 15_000 : false),
  })

export const historyQuery = (teamId: number, { id, version }: Experiment, metric: string) =>
  queryOptions({
    queryKey: [...listKey(teamId), id, 'history', metric, version],
    queryFn: ({ signal }) =>
      request<Timeseries>('GET', path(teamId, `${id}/timeseries_results/`), { signal, query: { metric_uuid: metric } }),
    // While all days are calculated, they appear one after the other.
    refetchInterval: ({ state }) => (state.data?.recalculation_status ? 3000 : false),
  })

export const recalculateHistory = (teamId: number, id: number, uuid: string) =>
  request<unknown>('POST', path(teamId, `${id}/recalculate_timeseries/`), { body: { metric: { uuid } } })

export const estimate = (teamId: number, plan: Plan) =>
  request<Estimate>('POST', path(teamId, 'calculate_running_time/'), { body: plan })

/** Queries for the results. They go to the server like those of insights. */
export const metricSpec = (id: number, metric: Metric) => ({
  query: { kind: 'ExperimentQuery', experiment_id: id, metric },
})
export const exposureSpec = (id: number, version: number) => ({
  // The version runs it again after a change of the criteria. The server ignores it.
  query: { kind: 'ExperimentExposureQuery', experiment_id: id, version },
})
