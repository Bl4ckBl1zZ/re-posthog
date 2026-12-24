import { formatValue } from '@/charts/core/format'

import type { ComparedVariant, Metric, ValueFormat, VariantResult } from './api'

/** Metrics whose value is a share of people. */
export const isShare = (metric: Metric) =>
  metric.metric_type === 'funnel' ||
  metric.metric_type === 'retention' ||
  (metric.metric_type === 'mean' && metric.threshold !== undefined)

/** The value of a variant, or null without data. */
export function valueOf(metric: Metric, result: VariantResult): number | null {
  if (metric.metric_type === 'quantile') return result.quantile_grid?.[0] ?? null
  const below =
    metric.metric_type === 'ratio' || metric.metric_type === 'retention'
      ? (result.denominator_sum ?? 0)
      : result.number_of_samples
  return below === 0 ? null : result.sum / below
}

const percent = new Intl.NumberFormat('en', { style: 'percent', maximumFractionDigits: 2 })
const number = new Intl.NumberFormat('en', { maximumFractionDigits: 3 })
const signed = new Intl.NumberFormat('en', { style: 'percent', maximumFractionDigits: 1, signDisplay: 'exceptZero' })
const signedNumber = new Intl.NumberFormat('en', { maximumFractionDigits: 3, signDisplay: 'exceptZero' })

export const formatAs = (kind: ValueFormat, value: number) => formatValue(value, { kind })
export function formatMetric(metric: Metric, value: number | null): string {
  if (value === null) return '–'
  if (isShare(metric)) return percent.format(value)
  return metric.value_format ? formatAs(metric.value_format.type, value) : number.format(value)
}
export const formatChange = (value: number, relative: boolean) => (relative ? signed : signedNumber).format(value)
export const formatChance = (value: number) =>
  value > 0.999 ? '> 99.9%' : value < 0.001 ? '< 0.1%' : percent.format(value)
export const formatP = (value: number) => (value < 0.0001 ? '< 0.0001' : value.toFixed(4))

export const intervalOf = (result: ComparedVariant) => result.credible_interval ?? result.confidence_interval

/** The middle of the interval is the difference itself: both methods are symmetric. */
export function changeOf(result: ComparedVariant): number | undefined {
  const interval = intervalOf(result)
  return interval && (interval[0] + interval[1]) / 2
}

const FAILURES: Record<string, string> = {
  'not-enough-exposures': 'fewer than 50 people saw it',
  'not-enough-metric-data': 'fewer than 5 people did it',
  'baseline-mean-is-zero': 'the baseline is zero',
}

/** Why there is no comparison, for people. */
export function whyNot(baseline: VariantResult, result: VariantResult): string {
  const of = (name: string, failures: string[] = []) => failures.map((failure) => `${name}: ${FAILURES[failure] ?? failure}`)
  const reasons = [...of(baseline.key, baseline.validation_failures), ...of(result.key, result.validation_failures)]
  return reasons.length > 0 ? `Not enough data yet. ${reasons.join('; ')}.` : 'The values do not vary enough to compare them.'
}

/** What a significant result means, given which direction is good. */
export function verdict(metric: Metric, result: ComparedVariant): 'better' | 'worse' | null {
  const change = changeOf(result)
  if (!result.significant || change === undefined || change === 0) return null
  return change > 0 === (metric.goal !== 'decrease') ? 'better' : 'worse'
}
