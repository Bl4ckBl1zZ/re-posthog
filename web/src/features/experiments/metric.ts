import { entityName, isEditableSeries, isSeriesComplete, seriesName } from '@/components/series/series'

import type { AnyMetric, Metric, Node, OldMetric } from './api'

const event = (): Node => ({ kind: 'EventsNode', event: null })

export const METRIC_TYPES = [
  {
    value: 'funnel',
    label: 'Funnel',
    description: 'The percentage of users exposed to the experiment who completed the funnel. Useful for measuring conversion rates.',
  },
  {
    value: 'mean',
    label: 'Mean',
    description: 'The value per user exposed to the experiment. Useful for measuring clicks, revenue or other numeric values.',
  },
  {
    value: 'ratio',
    label: 'Ratio',
    description: 'The ratio between two metrics. Useful when you want to divide by something else than users exposed to the experiment.',
  },
  {
    value: 'retention',
    label: 'Retention',
    description: 'The percentage of users exposed to the experiment who return after a certain period of time.',
  },
  {
    value: 'quantile',
    label: 'Percentile',
    description: 'A percentile of a numeric property across all events, such as p90 page load time. Useful for latency and other durations.',
  },
] as const

type Kept = Pick<Metric, 'uuid' | 'name' | 'goal'>

export function newMetric(type: Metric['metric_type'], { uuid, name, goal }: Kept = {}): Metric {
  const base = {
    kind: 'ExperimentMetric' as const,
    ...(uuid !== undefined && { uuid }),
    ...(name !== undefined && { name }),
    ...(goal !== undefined && { goal }),
  }
  switch (type) {
    case 'mean':
      return { ...base, metric_type: 'mean', source: event() }
    case 'funnel':
      return { ...base, metric_type: 'funnel', series: [event()] }
    case 'quantile':
      return { ...base, metric_type: 'quantile', quantile: 0.9, source: event() }
    case 'ratio':
      return { ...base, metric_type: 'ratio', numerator: event(), denominator: event() }
    case 'retention':
      return {
        ...base,
        metric_type: 'retention',
        start_event: { kind: 'ExperimentExposureNode' },
        completion_event: event(),
        retention_window_start: 1,
        retention_window_end: 7,
        retention_window_unit: 'day',
      }
  }
}

/** The events that it counts. */
export function nodesOf(metric: Metric): Node[] {
  switch (metric.metric_type) {
    case 'mean':
    case 'quantile':
      return [metric.source]
    case 'funnel':
      return metric.series
    case 'ratio':
      return [metric.numerator, metric.denominator]
    case 'retention':
      return [...(metric.start_event.kind === 'ExperimentExposureNode' ? [] : [metric.start_event]), metric.completion_event]
  }
}

/** Another type with the same events, as far as it has a place for them. */
export function withType(metric: Metric, type: Metric['metric_type']): Metric {
  if (type === metric.metric_type) return metric
  const next = newMetric(type, metric)
  const nodes = nodesOf(metric)
  const [first] = nodes
  if (!first) return next
  /** Steps and percentiles do not count how often something happens. */
  const { math: _math, math_property: property, math_property_type: _type, math_hogql: _hogql, ...plain } = first
  switch (next.metric_type) {
    case 'mean':
      return { ...next, source: first }
    case 'quantile':
      return { ...next, source: { ...plain, ...(property !== undefined && { math_property: property }) } }
    case 'funnel':
      return { ...next, series: nodes.map(({ math: _m, math_property: _p, math_property_type: _t, math_hogql: _h, ...step }) => step) }
    case 'ratio':
      return { ...next, numerator: first }
    case 'retention':
      return { ...next, completion_event: plain }
  }
}

/** A threshold needs a number for each person that only grows. */
export const canHaveThreshold = (math: string | undefined) => math === undefined || math === 'total' || math === 'sum'

/** Whether it is of a kind that nothing calculates any more. */
export const isOld = (metric: AnyMetric): metric is OldMetric => metric.kind !== 'ExperimentMetric'

const oldSeries = (metric: OldMetric): Node[] => (metric.count_query ?? metric.funnels_query)?.series ?? []

/** A metric with the same events that can be calculated, to look at and save. */
export function remake(old: OldMetric): Metric {
  const series = oldSeries(old).filter(isEditableSeries)
  const metric = newMetric(old.kind === 'ExperimentFunnelsQuery' ? 'funnel' : 'mean', old)
  if (metric.metric_type === 'funnel' && series.length > 0) return { ...metric, series }
  // Of several, only the first one counted.
  if (metric.metric_type === 'mean' && series[0]) return { ...metric, source: series[0] }
  return metric
}

/** Without what it was before, if somebody made it count something else. */
export function afterEdit(before: AnyMetric | null, after: Metric): Metric {
  if (before === null || isOld(before) || after.converted_from === undefined) return after
  const counts = ({ name: _name, goal: _goal, ...rest }: Metric) => JSON.stringify(rest)
  if (counts(before) === counts(after)) return after
  const { converted_from: _before, ...rest } = after
  return rest
}

/** The name somebody gave it, or what it measures. */
export function metricName(metric: AnyMetric): string {
  if (metric.name) return metric.name
  if (isOld(metric)) return oldSeries(metric).map(seriesName).join(' → ') || 'Metric without a name'
  const name = (node: Node) => {
    const measure = node.math && node.math !== 'total' ? `${node.math_property ?? node.math_hogql ?? node.math} of ` : ''
    return `${measure}${entityName(node)}`
  }
  switch (metric.metric_type) {
    case 'mean':
      return name(metric.source)
    case 'quantile':
      return `p${Number((metric.quantile * 100).toFixed(1))} of ${metric.source.math_property ?? 'a property'}`
    case 'funnel':
      return metric.series.map(name).join(' → ')
    case 'ratio':
      return `${name(metric.numerator)} / ${name(metric.denominator)}`
    case 'retention':
      return `Retention: ${name(metric.completion_event)}`
  }
}

/** Why it cannot be saved yet, or null. */
export function metricProblem(metric: Metric): string | null {
  if (!nodesOf(metric).every(isSeriesComplete)) return 'Finish the events first.'
  if (metric.metric_type === 'quantile' && !metric.source.math_property) return 'Choose the property to measure.'
  if (metric.metric_type === 'mean' && metric.threshold !== undefined && !(metric.threshold > 0)) return 'The threshold must be more than 0.'
  const limits =
    metric.metric_type === 'mean'
      ? [metric]
      : metric.metric_type === 'ratio'
        ? [metric.numerator_outlier_handling, metric.denominator_outlier_handling]
        : []
  if (limits.some((limit) => (limit?.lower_bound_percentile ?? 0) >= (limit?.upper_bound_percentile ?? 1))) {
    return 'The lower bound must be below the upper bound.'
  }
  if (metric.metric_type === 'retention' && metric.retention_window_start > metric.retention_window_end) {
    return 'The time to come back ends before it starts.'
  }
  return null
}
