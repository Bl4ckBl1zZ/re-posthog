import type { QueryNode } from '@/api/query'
import type { CohortChange } from '@/features/cohorts/api'

import { type Experiment, type Metric, type Node, variantsOf } from './api'
import { metricName } from './metric'

const DEFAULT_EVENTS = ['$feature_flag_called', '$experiment_exposure']

/** The event that says that somebody saw a variant, if it is not the usual one. */
export function customExposure({ exposure_criteria: { exposure_config: config } }: Experiment) {
  if (!config || (config.event !== undefined && DEFAULT_EVENTS.includes(config.event))) return null
  return config
}

/** A cohort of everybody who saw a variant since the launch. */
export function exposureCohort(experiment: Experiment): CohortChange {
  const key = experiment.feature_flag_key
  const variants = variantsOf(experiment).map((variant) => variant.key)
  const custom = customExposure(experiment)
  const event = custom?.id === undefined ? { key: custom?.event ?? '$feature_flag_called', event_type: 'events' as const } : { key: custom.id, event_type: 'actions' as const }
  const own = [
    ...(custom?.properties ?? []),
    ...(custom === null ? [{ type: 'event', key: '$feature_flag', operator: 'exact', value: [key] }] : []),
    { type: 'event', key: custom === null ? '$feature_flag_response' : `$feature/${key}`, operator: 'exact', value: variants },
  ]
  return {
    name: `Users exposed to experiment "${experiment.name}"`,
    is_static: false,
    filters: {
      properties: {
        type: 'OR',
        values: [
          {
            type: 'AND',
            values: [
              {
                type: 'behavioral',
                value: 'performed_event',
                ...event,
                explicit_datetime: experiment.start_date ?? '-30d',
                ...(experiment.end_date !== null && { explicit_datetime_to: experiment.end_date }),
                event_filters: own,
              },
            ],
          },
        ],
      },
    },
  }
}

const PERCENTILES: Record<number, string | undefined> = { 0.5: 'median', 0.75: 'p75', 0.9: 'p90', 0.95: 'p95', 0.99: 'p99' }

/** The metric as an insight, divided by variant. `null` where no insight shows the same. */
export function insightOf(experiment: Experiment, metric: Metric): { name: string; query: QueryNode } | null {
  const shared = {
    dateRange: { date_from: experiment.start_date, date_to: experiment.end_date },
    breakdownFilter: { breakdown: `$feature/${experiment.feature_flag_key}`, breakdown_type: 'event' },
    filterTestAccounts: experiment.exposure_criteria.filterTestAccounts ?? false,
  }
  const name = metricName(metric)
  const trend = (series: Node[], more: object = {}) => ({
    name,
    query: { kind: 'InsightVizNode', source: { kind: 'TrendsQuery', series, interval: 'day', ...shared, ...more } },
  })
  switch (metric.metric_type) {
    case 'mean':
      return trend([metric.source])
    case 'quantile': {
      // Insights know these percentiles by name.
      const math = PERCENTILES[metric.quantile]
      return math === undefined ? null : trend([{ ...metric.source, math }])
    }
    case 'ratio':
      return trend([metric.numerator, metric.denominator], { trendsFilter: { formula: 'A / B' } })
    case 'funnel':
      if (metric.series.length < 2) return trend(metric.series.map((step) => ({ ...step, math: 'dau' })))
      return {
        name,
        query: {
          kind: 'InsightVizNode',
          source: { kind: 'FunnelsQuery', series: metric.series, funnelsFilter: { funnelVizType: 'steps' }, ...shared },
        },
      }
    case 'retention':
      return null
  }
}
