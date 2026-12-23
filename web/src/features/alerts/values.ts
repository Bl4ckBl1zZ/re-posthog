import type { Alert, AlertInput, CheckInterval, Condition, DetectorKind, Source } from './api'

/** What the form of an alert holds. Numbers are text while someone types them. */
export interface AlertValues {
  name: string
  insight: number | null
  rule: Condition | 'unusual'
  lower: string
  upper: string
  /** Limits of a change can be in percent. */
  percent: boolean
  detector: DetectorKind
  sensitivity: string
  window: string
  series: string
  ongoing: boolean
  column: string
  rows: string
  /** One message until it has ended, and not one at each check. */
  once: boolean
  interval: CheckInterval
  time: string
  quietFrom: string
  quietTo: string
  skipWeekend: boolean
  people: string[]
}

export type InsightKind = 'TrendsQuery' | 'HogQLQuery' | 'FunnelsQuery'

/** The kind of the query, without the nodes around it that say how to show it. */
export function kindOf(query: Source['query']): InsightKind | null {
  let node = query
  while (node?.source && typeof node.source === 'object') node = node.source as Record<string, unknown>
  const kind = node?.kind
  return kind === 'TrendsQuery' || kind === 'HogQLQuery' || kind === 'FunnelsQuery' ? kind : null
}

const KINDS: Record<string, InsightKind> = {
  TrendsAlertConfig: 'TrendsQuery',
  HogQLAlertConfig: 'HogQLQuery',
  FunnelsAlertConfig: 'FunnelsQuery',
}
export const kindOfConfig = (type: string | undefined) => KINDS[type ?? ''] ?? null

const shown = (value: unknown, times = 1) => (typeof value === 'number' ? String(Number((value * times).toPrecision(12))) : '')
const text = (value: unknown) => (typeof value === 'string' ? value : '')

export function toValues(alert: Alert | null, me: string): AlertValues {
  const limits = alert?.threshold?.configuration
  const percent = alert ? limits?.type === 'percentage' : true
  const config = alert?.config
  const quiet = alert?.schedule_restriction?.blocked_windows[0]
  return {
    name: alert?.name ?? '',
    insight: alert?.insight.id ?? null,
    rule: alert?.detector_config ? 'unusual' : (alert?.condition.type ?? 'absolute_value'),
    lower: shown(limits?.bounds?.lower, percent ? 100 : 1),
    upper: shown(limits?.bounds?.upper, percent ? 100 : 1),
    percent,
    detector: alert?.detector_config?.type ?? 'zscore',
    sensitivity: shown(alert?.detector_config?.threshold ?? 0.95),
    window: shown(alert?.detector_config?.window ?? 30),
    series: shown(typeof config?.series_index === 'number' ? config.series_index + 1 : 1),
    ongoing: config?.check_ongoing_interval === true,
    column: text(config?.column),
    rows: text(config?.evaluation) || 'last_row',
    once: config?.once === true,
    interval: alert?.calculation_interval ?? 'daily',
    time: alert?.schedule_start_time ?? '',
    quietFrom: quiet?.start ?? '',
    quietTo: quiet?.end ?? '',
    skipWeekend: alert?.skip_weekend ?? false,
    people: alert ? alert.subscribed_users.map(({ uuid }) => uuid) : [me],
  }
}

/** What is sent for them. Parts of the old settings that the form does not know stay. */
export function toInput(values: AlertValues, kind: InsightKind | null, old: Alert | null): Omit<AlertInput, 'enabled'> {
  const isUnusual = values.rule === 'unusual'
  const isChange = values.rule === 'relative_increase' || values.rule === 'relative_decrease'
  const percent = isChange && values.percent
  const limit = (typed: string) => {
    const value = Number(typed.replace(',', '.'))
    return typed.trim() === '' || Number.isNaN(value) ? null : percent ? value / 100 : value
  }
  const kept = old?.config && kindOfConfig(old.config.type) === kind ? old.config : null
  const once = values.once || kept?.once !== undefined ? { once: values.once } : null
  const ongoing = { check_ongoing_interval: values.ongoing }
  const otherWindows = old?.schedule_restriction?.blocked_windows.slice(1) ?? []
  const hasQuiet = values.quietFrom !== '' && values.quietTo !== ''
  return {
    name: values.name,
    insight: values.insight ?? 0,
    subscribed_users: values.people,
    condition: { type: values.rule === 'unusual' ? 'absolute_value' : values.rule },
    threshold: isUnusual
      ? null
      : {
          configuration: {
            type: percent ? 'percentage' : 'absolute',
            bounds: { lower: isChange ? null : limit(values.lower), upper: limit(values.upper) },
          },
        },
    detector_config: isUnusual
      ? {
          ...(old?.detector_config?.type === values.detector && old.detector_config),
          type: values.detector,
          threshold: Number(values.sensitivity),
          window: Number(values.window),
        }
      : null,
    config:
      kind === 'TrendsQuery'
        ? { ...kept, type: 'TrendsAlertConfig', series_index: Math.max(0, Number(values.series) - 1), ...ongoing, ...once }
        : kind === 'HogQLQuery'
          ? { ...kept, type: 'HogQLAlertConfig', column: values.column || null, evaluation: values.rows, ...once }
          : kind === 'FunnelsQuery'
            ? { ...kept, type: 'FunnelsAlertConfig', ...once }
            : null,
    calculation_interval: values.interval,
    schedule_start_time: values.time || null,
    schedule_restriction: hasQuiet
      ? { blocked_windows: [{ start: values.quietFrom, end: values.quietTo }, ...otherWindows] }
      : null,
    skip_weekend: values.skipWeekend,
  }
}

/** Only the fields that differ, so that what a colleague changed meanwhile stays. */
export function difference<T extends object>(next: T, before: T): Partial<T> {
  const keys = Object.keys(next) as (keyof T)[]
  return Object.fromEntries(
    keys.filter((key) => JSON.stringify(next[key]) !== JSON.stringify(before[key])).map((key) => [key, next[key]]),
  ) as Partial<T>
}
