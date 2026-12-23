import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { ActionsNode, EventsNode } from '@/components/series/series'

export type Node = EventsNode | ActionsNode
export type TimeUnit = 'minute' | 'hour' | 'day' | 'week'

interface MetricBase {
  kind: 'ExperimentMetric'
  uuid?: string
  name?: string
  goal?: 'increase' | 'decrease'
  conversion_window?: number
  conversion_window_unit?: TimeUnit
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
  funnel_order_type?: 'ordered' | 'unordered'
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

export type Metric = MeanMetric | FunnelMetric | RatioMetric | RetentionMetric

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
export type Status = 'draft' | 'running' | 'paused' | 'stopped'
export type Role = 'primary' | 'secondary'

export interface SharedLink {
  id: number
  saved_metric: number
  name: string
  metadata: { type: Role }
  query: Metric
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
  query: Metric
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
  metrics: Metric[]
  metrics_secondary: Metric[]
  saved_metrics: SharedLink[]
  stats_config: StatsConfig
  excluded_variants: string[]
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
}

export interface Exposures {
  timeseries: { variant: string; days: string[]; exposure_counts: number[] }[]
  total_exposures: Record<string, number>
  sample_ratio_mismatch: { expected: Record<string, number>; p_value: number } | null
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
}

export const experimentsQuery = (teamId: number, filter: ListFilter) =>
  queryOptions({
    queryKey: [...listKey(teamId), 'list', filter],
    queryFn: ({ signal }) =>
      request<Page<Experiment>>('GET', path(teamId), { signal, query: { ...filter, limit: 500 } }),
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
  metrics?: Metric[]
  metrics_secondary?: Metric[]
  saved_metrics_ids?: { id: number; metadata: { type: Role } }[]
  exposure_criteria?: ExposureCriteria
  stats_config?: StatsConfig
  excluded_variants?: string[]
  holdout_id?: number | null
  feature_flag?: NewExperiment['feature_flag']
  deleted?: boolean
  version?: number
}

export const createExperiment = (teamId: number, body: NewExperiment) =>
  request<Experiment>('POST', path(teamId), { body })

export const updateExperiment = (teamId: number, id: number, body: ExperimentChange) =>
  request<Experiment>('PATCH', path(teamId, `${id}/`), { body: { ...body, allow_unknown_events: true } })

export type Action =
  | { action: 'launch' | 'pause' | 'resume' | 'reset' | 'unarchive' }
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

/** Queries for the results. They go to the server like those of insights. */
export const metricSpec = (id: number, metric: Metric) => ({
  query: { kind: 'ExperimentQuery', experiment_id: id, metric },
})
export const exposureSpec = (id: number, version: number) => ({
  // The version runs it again after a change of the criteria. The server ignores it.
  query: { kind: 'ExperimentExposureQuery', experiment_id: id, version },
})
