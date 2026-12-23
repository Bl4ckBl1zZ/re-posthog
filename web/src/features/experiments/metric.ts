import { entityName, isEditableSeries, isSeriesComplete, seriesName } from '@/components/series/series'

import type { AnyMetric, Metric, Node, OldMetric } from './api'

const event = (): Node => ({ kind: 'EventsNode', event: null })

export const METRIC_TYPES = [
  { value: 'funnel', label: 'Funnel', description: 'How many people do something after they saw a variant' },
  { value: 'mean', label: 'Mean', description: 'How often each person does it, or the value of a property' },
  { value: 'ratio', label: 'Ratio', description: 'One number divided by another, such as money per order' },
  { value: 'quantile', label: 'Percentile', description: 'A value that most events stay below, such as the loading time of 90% of the pages' },
  { value: 'retention', label: 'Retention', description: 'How many people come back later' },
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
  const nodes =
    metric.metric_type === 'mean' || metric.metric_type === 'quantile'
      ? [metric.source]
      : metric.metric_type === 'funnel'
        ? metric.series
        : metric.metric_type === 'ratio'
          ? [metric.numerator, metric.denominator]
          : [metric.completion_event, ...(metric.start_event.kind === 'ExperimentExposureNode' ? [] : [metric.start_event])]
  if (!nodes.every(isSeriesComplete)) return 'Finish the events first.'
  if (metric.metric_type === 'quantile' && !metric.source.math_property) return 'Choose the property to measure.'
  if (metric.metric_type === 'retention' && metric.retention_window_start > metric.retention_window_end) {
    return 'The time to come back ends before it starts.'
  }
  return null
}
