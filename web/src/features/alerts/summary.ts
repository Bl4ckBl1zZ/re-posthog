import { type AlertInput, intervalOf } from './api'
import { plural } from '@/lib/format'

export interface AlertSummary {
  /** Such as `value below 100`. */
  fires: string
  /** Such as `every day`. */
  runs: string
  /** Such as `2 people + 1 destination`. */
  tells: string
}

type Described = Pick<AlertInput, 'condition' | 'threshold' | 'detector_config' | 'calculation_interval'>

function describeLimits({ condition, threshold }: Pick<Described, 'condition' | 'threshold'>): string {
  const { type, bounds } = threshold?.configuration ?? {}
  const isPercent = type === 'percentage'
  const show = (value: number | null | undefined) =>
    typeof value === 'number' && !Number.isNaN(value) ? `${Number((isPercent ? value * 100 : value).toPrecision(12))}${isPercent ? '%' : ''}` : null
  const [lower, upper] = [show(bounds?.lower), show(bounds?.upper)]
  const what = condition.type === 'relative_increase' ? 'increase' : condition.type === 'relative_decrease' ? 'decrease' : 'value'
  if (lower !== null && upper !== null) return `${what} outside ${lower} – ${upper}`
  if (lower !== null) return `${what} below ${lower}`
  if (upper !== null) return `${what} above ${upper}`
  return `${what} breaches a threshold`
}

/** One line on what an alert does, for lists and before it is created. */
export function describeAlert(alert: Described, people: number, destinations: number): AlertSummary {
  const tells = [
    ...(people > 0 ? [plural(people, 'person', 'people')] : []),
    ...(destinations > 0 ? [plural(destinations, 'destination')] : []),
  ]
  return {
    fires: alert.detector_config ? 'an anomaly' : describeLimits(alert),
    runs: alert.calculation_interval === 'real_time' ? 'in real time' : `every ${intervalOf(alert.calculation_interval).phrase}`,
    tells: tells.join(' + ') || 'no one',
  }
}
