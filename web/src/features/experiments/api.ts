import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { ActionsNode, EventsNode } from '@/components/series/series'
import type { Condition } from '@/features/flags/api'

export type Node = EventsNode | ActionsNode
export type TimeUnit = 'minute' | 'hour' | 'day' | 'week'

export interface Breakdown {
  property: string
  type: 'event' | 'person' | 'group'
  group_type_index?: number
}

export type ValueFormat = 'currency' | 'duration' | 'duration_ms' | 'percentage' | 'percentage_scaled'

/** Values below and above count as the value at these percentiles. */
export interface Limits {
  lower_bound_percentile?: number
  upper_bound_percentile?: number
  ignore_zeros?: boolean
}

interface MetricBase {
  kind: 'ExperimentMetric'
  uuid?: string
  name?: string
  goal?: 'increase' | 'decrease'
  conversion_window?: number
  conversion_window_unit?: TimeUnit
  breakdownFilter?: { breakdowns?: Breakdown[] }
  /** How a value is shown. Without it, as a number. */
  value_format?: { type: ValueFormat }
  /** What it was before the move from PostHog, if it had to be converted. */
  converted_from?: unknown
}

export interface MeanMetric extends MetricBase, Limits {
  metric_type: 'mean'
  source: Node
  /** Counts who reaches it, in place of the value. */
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
  numerator_outlier_handling?: Limits
  denominator_outlier_handling?: Limits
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
  exposure_config?: { kind: string; event?: string; id?: number; name?: string; properties?: unknown[] } | null
  activation_config?: unknown
}

export interface StatsConfig {
  method?: 'bayesian' | 'frequentist'
  baseline_variant_key?: string
  bayesian?: { ci_level?: number }
  frequentist?: { alpha?: number; sequential_testing_enabled?: boolean; sequential_tuning_parameter?: number }
  cuped?: { enabled?: boolean; lookback_days?: number }
}

export type Conclusion = 'won' | 'lost' | 'inconclusive' | 'stopped_early' | 'invalid'
export interface Person {
  id?: number
  first_name: string
  email: string
}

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
  tags: string[]
  created_by: Person | null
  linked_experiments: { id: number; name: string; is_running: boolean }[]
  created_at: string
}

/** What was planned, and what it was calculated from. */
export interface RunningTime {
  minimum_detectable_effect?: number | null
  /** Days in all. */
  recommended_running_time?: number | null
  recommended_sample_size?: number | null
  exposure_estimate_config?: PlanConfig | null
}
export interface PlanConfig {
  mode?: 'automatic' | 'manual'
  metric_type?: Plan['metric_type']
  /** A share between 0 and 1 for a funnel. */
  baseline_value?: number
  exposure_rate_per_day?: number
  calculated_at?: string
}

/** Notes of the team about the variants, by their key. The server keeps what it does not know. */
export interface Parameters {
  variant_notes?: Record<string, string>
  /** Ids of uploaded pictures. */
  variant_screenshot_media_ids?: Record<string, string | string[]>
  [name: string]: unknown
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
      groups: Condition[]
      multivariate?: { variants: Variant[] } | null
      payloads?: Record<string, unknown> | null
      aggregation_group_type_index?: number | null
    }
    ensure_experience_continuity?: boolean
  }
  holdout: Holdout | null
  holdout_id: number | null
  exposure_criteria: ExposureCriteria
  metrics: AnyMetric[]
  metrics_secondary: AnyMetric[]
  saved_metrics: SharedLink[]
  stats_config: StatsConfig
  excluded_variants: string[]
  running_time_calculation: RunningTime
  /** Only people whose time to convert is over count. */
  only_count_matured_users: boolean
  primary_metrics_ordered_uuids: string[] | null
  secondary_metrics_ordered_uuids: string[] | null
  parameters: Parameters
  tags: string[]
  /** Who gets a mail when a metric becomes significant. */
  notify_user_ids: number[]
  can_freeze_exposure: boolean
  conclusion: Conclusion | null
  conclusion_comment: string | null
  archived: boolean
  version: number
  created_by: Person | null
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

/** The variants that count, the baseline first. */
export function analysedVariants(experiment: Experiment): Variant[] {
  const baseline = baselineOf(experiment)
  const counted = variantsOf(experiment).filter(({ key }) => !experiment.excluded_variants.includes(key))
  return counted.toSorted((a, b) => Number(b.key === baseline) - Number(a.key === baseline))
}

/** What the others are compared with. */
export function baselineOf(experiment: Experiment): string {
  const keys = variantsOf(experiment).map(({ key }) => key)
  const chosen = experiment.stats_config.baseline_variant_key
  if (chosen !== undefined && keys.includes(chosen)) return chosen
  return keys.includes('control') ? 'control' : (keys[0] ?? 'control')
}

/** The variant that everybody gets, once one was shipped. */
export function shippedVariant({ feature_flag: flag }: Experiment): string | undefined {
  const whole = flag.filters.multivariate?.variants.find(({ rollout_percentage: share }) => share === 100)
  return whole && flag.filters.groups.some(({ properties, rollout_percentage: share }) => (properties ?? []).length === 0 && (share ?? 100) === 100)
    ? whole.key
    : undefined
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
  /** One id, or a JSON list. */
  created_by_id?: number | string | undefined
  /** JSON lists. */
  tags?: string | undefined
  excluded_tags?: string | undefined
  feature_flag_id?: number
  /** A field, with `-` for the reverse. */
  order?: string | undefined
  limit?: number
  offset?: number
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

export interface FlagSettings {
  filters: { multivariate: { variants: Variant[] }; groups: { rollout_percentage: number }[] }
  ensure_experience_continuity?: boolean
}

export interface NewExperiment extends Omit<ExperimentChange, 'feature_flag'> {
  name: string
  feature_flag_key: string
  /** Without it, an existing flag stays as it is. */
  feature_flag?: FlagSettings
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
  feature_flag?: FlagSettings
  /** Changes the flag also after the launch. */
  update_feature_flag_params?: boolean
  running_time_calculation?: RunningTime
  only_count_matured_users?: boolean
  primary_metrics_ordered_uuids?: string[]
  secondary_metrics_ordered_uuids?: string[]
  parameters?: Parameters
  tags?: string[]
  notify_user_ids?: number[]
  start_date?: string
  end_date?: string
  conclusion?: Conclusion | null
  conclusion_comment?: string | null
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

export const deleteExperiment = (teamId: number, id: number, deleted = true) =>
  request<Experiment>('PATCH', path(teamId, `${id}/`), { body: { deleted } })

/** All that a list is about, also on other pages. */
export const matchingExperiments = (teamId: number, filter: ListFilter) =>
  request<{ ids: number[]; total: number }>('GET', path(teamId, 'matching_ids/'), { query: { ...filter } })

export const tagExperiments = (teamId: number, body: { ids: number[]; action: 'add' | 'remove' | 'set'; tags: string[] }) =>
  request<{ updated: { id: number; tags: string[] }[]; skipped: { id: number; reason: string }[] }>('POST', path(teamId, 'bulk_update_tags/'), { body })

/** How much the project experiments. */
export interface Velocity {
  launched_last_30d: number
  launched_previous_30d: number
  percent_change: number
  active_experiments: number
  completed_last_30d: number
}
export const velocityQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...listKey(teamId), 'stats'],
    queryFn: ({ signal }) => request<Velocity>('GET', path(teamId, 'stats/'), { signal }),
  })

export type Action =
  | { action: 'launch' | 'pause' | 'resume' | 'reset' | 'unarchive' | 'freeze_exposure' | 'unfreeze_exposure' }
  | { action: 'archive'; body: { disable_feature_flag: boolean } }
  | { action: 'end'; body: { conclusion: Conclusion | null; conclusion_comment: string } }
  | {
      action: 'ship_variant'
      body: { variant_key: string; release_to_everyone: boolean; conclusion: Conclusion | null; conclusion_comment: string }
    }
  | { action: 'duplicate'; body: { name: string; feature_flag_key: string } }
  | { action: 'copy_to_project'; body: { target_team_id: number; name: string; feature_flag_key: string } }

export const actOn = (teamId: number, id: number, action: Action) =>
  request<Experiment>('POST', path(teamId, `${id}/${action.action}/`), { body: 'body' in action ? action.body : {} })

export const sharedMetricsQuery = (teamId: number) =>
  queryOptions({
    queryKey: keys.shared(teamId),
    queryFn: ({ signal }) =>
      request<Page<SharedMetric>>('GET', projectPath(teamId, 'experiment_saved_metrics/'), { signal, query: { limit: 500 } }),
  })

export const sharedMetricQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: [...keys.shared(teamId), id],
    queryFn: ({ signal }) => request<SharedMetric>('GET', projectPath(teamId, `experiment_saved_metrics/${id}/`), { signal }),
  })

export type SharedMetricChange = Partial<Pick<SharedMetric, 'name' | 'description' | 'tags'>> & { query?: Metric }
export const saveSharedMetric = (teamId: number, id: number | null, body: SharedMetricChange) =>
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
/** The server reads the settings from the experiment. Here they say that the result is another one. */
export const resultSpec = (experiment: Experiment, metric: Metric) => {
  const { exposure_criteria, stats_config, excluded_variants, only_count_matured_users, end_date, start_date } = experiment
  const settings = { exposure_criteria, stats_config, excluded_variants, only_count_matured_users, start_date, end_date }
  return { query: { ...metricSpec(experiment.id, metric).query, settings } }
}
export const exposureSpec = (id: number, version: number) => ({
  // The version runs it again after a change of the criteria. The server ignores it.
  query: { kind: 'ExperimentExposureQuery', experiment_id: id, version },
})
