import type { Alert, AlertInput, CheckInterval, Condition, Detector, DetectorKind, NewDestination } from './api'
import { fromStepChoice, type InsightFacts, type InsightKind, toStepChoice } from './insight-facts'

export { type InsightKind, kindOf, whyNoAlerts } from './insight-facts'

export interface QuietTime {
  start: string
  end: string
}

/** What the form of an alert holds. Numbers are text while someone types them. */
export interface AlertValues {
  name: string
  insight: number | null
  mode: 'threshold' | 'detector'
  condition: Condition
  lower: string
  upper: string
  /** Limits of a change can be in percent. */
  percent: boolean
  detector: DetectorKind
  sensitivity: string
  /** Of `iqr`. */
  multiplier: string
  window: string
  /** Looks at the change from one value to the next. */
  differences: boolean
  smoothing: string
  /** Position of the line that is watched. */
  series: string
  ongoing: boolean
  /** Complete periods that are left out. */
  delay: string
  /** Of a funnel, see `stepChoices`. */
  step: string
  column: string
  labelColumn: string
  rows: string
  /** One message until it has ended, and not one at each check. */
  once: boolean
  /** One more message when it is over. */
  tellEnd: boolean
  interval: CheckInterval
  time: string
  quiet: QuietTime[]
  skipWeekend: boolean
  people: string[]
  enabled: boolean
  /** Chats and webhooks that are added with the form. */
  targets: NewDestination[]
}

const KINDS: Record<string, InsightKind> = {
  TrendsAlertConfig: 'TrendsQuery',
  HogQLAlertConfig: 'HogQLQuery',
  FunnelsAlertConfig: 'FunnelsQuery',
}
export const kindOfConfig = (type: string | undefined) => KINDS[type ?? ''] ?? null

const shown = (value: unknown, times = 1) => (typeof value === 'number' ? String(Number((value * times).toPrecision(12))) : '')
const text = (value: unknown) => (typeof value === 'string' ? value : '')

/** How many values to compare with: about a week of short periods, three months of days. */
export const usualWindow = (interval: CheckInterval) =>
  ({ real_time: 90, every_15_minutes: 672, hourly: 168, daily: 90, weekly: 26, monthly: 12 })[interval]

/** `steps`: how many the funnel has. */
export function toValues(alert: Alert | null, me: string, steps = 0): AlertValues {
  const limits = alert?.threshold?.configuration
  const percent = limits?.type === 'percentage'
  const config = alert?.config
  const detector = alert?.detector_config
  const interval = alert?.calculation_interval ?? 'daily'
  return {
    name: alert?.name ?? '',
    insight: alert?.insight.id ?? null,
    mode: detector ? 'detector' : 'threshold',
    condition: alert?.condition.type ?? 'absolute_value',
    lower: shown(limits?.bounds?.lower, percent ? 100 : 1),
    upper: shown(limits?.bounds?.upper, percent ? 100 : 1),
    percent,
    detector: detector?.type ?? 'zscore',
    sensitivity: shown(detector?.threshold ?? 0.95),
    multiplier: shown(detector?.multiplier ?? 1.5),
    // 30 is what the server takes for one that says nothing.
    window: shown(detector ? (detector.window ?? 30) : usualWindow(interval)),
    differences: detector ? (detector.preprocessing?.diffs_n ?? 0) > 0 : true,
    smoothing: shown(detector?.preprocessing?.smooth_n ?? 0),
    series: shown(typeof config?.series_index === 'number' ? config.series_index : 0),
    ongoing: config?.check_ongoing_interval === true,
    delay: shown(alert?.evaluation_delay_intervals ?? 0),
    step: toStepChoice(config, steps),
    column: text(config?.column),
    labelColumn: text(config?.label_column),
    rows: text(config?.evaluation) || 'last_row',
    once: config?.once === true,
    tellEnd: config?.notify_on_end === true,
    interval,
    time: alert?.schedule_start_time ?? '',
    quiet: alert?.schedule_restriction?.blocked_windows ?? [],
    skipWeekend: alert?.skip_weekend ?? false,
    people: alert ? alert.subscribed_users.map(({ uuid }) => uuid) : [me],
    enabled: alert?.enabled ?? true,
    targets: [],
  }
}

const numberOf = (typed: string): number | null => {
  const value = Number(typed.replace(',', '.'))
  return typed.trim() === '' || Number.isNaN(value) ? null : value
}

/** The limits as numbers, in percent if they are. */
export const boundsOf = ({ lower, upper }: Pick<AlertValues, 'lower' | 'upper'>) => ({ lower: numberOf(lower), upper: numberOf(upper) })

export const isRelative = ({ condition }: Pick<AlertValues, 'condition'>) => condition !== 'absolute_value'

/** The current period can only be checked for something that grows, or it would fire at the start of each. */
export const canCheckOngoing = (values: AlertValues, facts: InsightFacts) =>
  facts.isOverTime &&
  !facts.leavesOutCurrent &&
  (values.mode === 'detector' || (values.condition !== 'relative_decrease' && numberOf(values.upper) !== null))

export function toDetector(values: AlertValues, old: Detector | null | undefined): Detector {
  const kept = old?.type === values.detector ? old : null
  const { diffs_n: _diffs, smooth_n: _smooth, ...others } = kept?.preprocessing ?? {}
  const smoothing = numberOf(values.smoothing) ?? 0
  const preprocessing = { ...others, ...(values.differences && { diffs_n: 1 }), ...(smoothing > 0 && { smooth_n: smoothing }) }
  const { preprocessing: _before, ...rest } = kept ?? {}
  return {
    ...rest,
    type: values.detector,
    ...(values.detector === 'iqr' ? { multiplier: numberOf(values.multiplier) ?? 1.5 } : { threshold: numberOf(values.sensitivity) ?? 0.95 }),
    window: numberOf(values.window) ?? usualWindow(values.interval),
    ...(Object.keys(preprocessing).length > 0 && { preprocessing }),
  }
}

/** Whether complete periods can be left out. */
export const canDelay = (values: AlertValues, facts: InsightFacts) => facts.isOverTime && !(values.ongoing && canCheckOngoing(values, facts))

/** What is sent for them. Parts of the old settings that the form does not know stay. */
export function toInput(values: AlertValues, facts: InsightFacts, old: Alert | null): Omit<AlertInput, 'destinations'> {
  const { kind } = facts
  const isDetector = values.mode === 'detector'
  const percent = isRelative(values) && (values.percent || kind === 'FunnelsQuery')
  const scaled = (value: number | null) => (value === null ? null : percent ? Number((value / 100).toPrecision(12)) : value)
  const bounds = boundsOf(values)
  const kept = old?.config && kindOfConfig(old.config.type) === kind ? old.config : null
  const flag = (name: string, on: boolean) => (on || kept?.[name] !== undefined ? { [name]: on } : null)
  const flags = { ...flag('once', values.once), ...flag('notify_on_end', values.tellEnd) }
  const ongoing = values.ongoing && canCheckOngoing(values, facts)
  const label = values.labelColumn !== '' || kept?.label_column !== undefined ? { label_column: values.labelColumn || null } : null
  const config = () => {
    switch (kind) {
      case 'TrendsQuery':
        return { ...kept, type: 'TrendsAlertConfig', series_index: Number(values.series) || 0, check_ongoing_interval: ongoing, ...flags }
      case 'HogQLQuery':
        return { ...kept, type: 'HogQLAlertConfig', column: values.column || null, evaluation: values.rows, ...label, ...flags }
      case 'FunnelsQuery':
        return {
          ...kept,
          type: 'FunnelsAlertConfig',
          ...(facts.isOverTime ? { check_ongoing_interval: ongoing } : fromStepChoice(values.step)),
          ...flags,
        }
      default:
        return null
    }
  }
  return {
    name: values.name.trim(),
    insight: values.insight ?? 0,
    subscribed_users: values.people,
    condition: { type: isDetector ? 'absolute_value' : values.condition },
    threshold: isDetector
      ? null
      : { configuration: { type: percent ? 'percentage' : 'absolute', bounds: { lower: scaled(bounds.lower), upper: scaled(bounds.upper) } } },
    detector_config: isDetector ? toDetector(values, old?.detector_config) : null,
    config: config(),
    evaluation_delay_intervals: canDelay(values, facts) ? (numberOf(values.delay) ?? 0) : 0,
    calculation_interval: values.interval,
    schedule_start_time: values.time || null,
    schedule_restriction: values.quiet.length > 0 ? { blocked_windows: values.quiet } : null,
    skip_weekend: values.skipWeekend,
    enabled: values.enabled,
  }
}

/** What is wrong on the first step, or `undefined`. */
export function monitorProblem(values: AlertValues, facts: InsightFacts | null): string | undefined {
  if (values.name.trim() === '') return 'Enter an alert name.'
  if (values.insight === null || !facts) return 'Choose an insight.'
  if (values.mode === 'detector') {
    const window = numberOf(values.window)
    if (window === null || window < 5 || window > 1000 || !Number.isInteger(window)) return 'The window size must be 5 to 1000.'
    return undefined
  }
  return boundsProblem(values)
}

export function boundsProblem(values: AlertValues): string | undefined {
  const { lower, upper } = boundsOf(values)
  if (lower === null && upper === null) return 'Enter at least one threshold.'
  if (lower !== null && upper !== null && lower > upper) return '"Less than" must be below "More than".'
  return undefined
}

const DAY = 1440
/** As on the server. */
export const MAX_QUIET = 5
const minuteOf = (time: string) => {
  const [hours = '', minutes = ''] = time.split(':')
  return /^\d{2}:\d{2}$/.test(time) ? Number(hours) * 60 + Number(minutes) : null
}

/** Which minutes of the day are quiet, as parts from 0 to 1 for a line that shows the day. */
export function quietParts(quiet: readonly QuietTime[]): { from: number; to: number }[] {
  return quiet.flatMap(({ start, end }) => {
    const [from, to] = [minuteOf(start), minuteOf(end)]
    if (from === null || to === null || from === to) return []
    if (from < to) return [{ from: from / DAY, to: to / DAY }]
    return [{ from: from / DAY, to: 1 }, ...(to > 0 ? [{ from: 0, to: to / DAY }] : [])]
  })
}

/** What is wrong with the quiet hours, and with which of them. */
export function quietProblem(quiet: readonly QuietTime[]): { message: string; index: number | null } | null {
  const covered = new Set<number>()
  for (const [index, { start, end }] of quiet.entries()) {
    const [from, to] = [minuteOf(start), minuteOf(end)]
    if (from === null || to === null) return { message: 'Each period needs a start and an end.', index }
    const length = (to + DAY - from) % DAY
    if (length < 30) return { message: 'A period must have at least 30 minutes.', index }
    for (let minute = 0; minute < length; minute++) covered.add((from + minute) % DAY)
  }
  return covered.size === DAY ? { message: 'Leave at least one time of the day free.', index: null } : null
}

/** Only the fields that differ, so that what a colleague changed meanwhile stays. */
export function difference<T extends object>(next: T, before: T): Partial<T> {
  const keys = Object.keys(next) as (keyof T)[]
  return Object.fromEntries(
    keys.filter((key) => JSON.stringify(next[key]) !== JSON.stringify(before[key])).map((key) => [key, next[key]]),
  ) as Partial<T>
}
