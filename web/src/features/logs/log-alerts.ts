import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import { type Alert, type AlertInput, alertsKey, alertsPath } from '@/features/alerts/api'

import type { AttributeFilter, Level, LogsFilter, Trigger } from './api'

/**
 * An alert on logs is one on a query that counts them. Its filters and limits stand in the settings of the
 * alert, so that they can be changed as a form later.
 */
export interface LogsAlert {
  filter: Omit<LogsFilter, 'dateRange'>
  trigger: Trigger
}

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null

/** Null for alerts on other things, and for those that were made without this form: they are changed at the alerts. */
export function logsOf(alert: Alert): LogsAlert | null {
  const logs = alert.config?.logs
  if (!isObject(logs) || !isObject(logs.filter) || !isObject(logs.trigger)) return null
  return logs as unknown as LogsAlert
}

export interface Draft {
  name: string
  levels: Level[]
  services: string[]
  filters: AttributeFilter[]
  search: string
  operator: Trigger['operator']
  threshold: string
  window: string
  datapoints: string
  periods: string
  cooldown: string
  /** One more message when it is over. */
  tellEnd: boolean
  quietFrom: string
  quietTo: string
  /** UUIDs. */
  people: string[]
  skipWeekend: boolean
}

export const WINDOWS = [
  { value: '5', label: '5 minutes' },
  { value: '10', label: '10 minutes' },
  { value: '15', label: '15 minutes' },
  { value: '30', label: '30 minutes' },
  { value: '60', label: '1 hour' },
  { value: '180', label: '3 hours' },
  { value: '360', label: '6 hours' },
  { value: '1440', label: '1 day' },
] as const

const text = (value: unknown, initial: string) => (typeof value === 'number' ? String(value) : initial)

export function toDraft(alert: Alert | null, filter: Partial<LogsFilter>, me: string): Draft {
  const logs = alert && logsOf(alert)
  const from = logs?.filter ?? filter
  const trigger = logs?.trigger
  const quiet = alert?.schedule_restriction?.blocked_windows[0]
  return {
    name: alert?.name ?? '',
    // Those of the list stay as they are, also if it shows all levels.
    levels: from.severityLevels ?? (alert || Object.keys(filter).length > 0 ? [] : ['error', 'fatal']),
    services: from.serviceNames ?? [],
    filters: from.filterGroup ?? [],
    search: from.searchTerm ?? '',
    operator: trigger?.operator ?? 'above',
    threshold: text(trigger?.threshold, '100'),
    window: text(trigger?.windowMinutes, '5'),
    datapoints: text(trigger?.datapoints, '1'),
    periods: text(trigger?.periods, '1'),
    cooldown: text(alert?.config?.cooldown_minutes, '0'),
    // On for a new one, as in PostHog. One that was saved without it sends no such message.
    tellEnd: alert === null || alert.config?.notify_on_end === true,
    quietFrom: quiet?.start.slice(0, 5) ?? '',
    quietTo: quiet?.end.slice(0, 5) ?? '',
    people: alert ? alert.subscribed_users.map(({ uuid }) => uuid) : [me],
    skipWeekend: alert?.skip_weekend ?? false,
  }
}

/** Short windows are checked as often as the server can. */
const isOften = (minutes: number) => minutes < 15

export function toLogsAlert(draft: Draft): LogsAlert {
  const minutes = Number(draft.window)
  return {
    filter: {
      ...(draft.search.trim() !== '' && { searchTerm: draft.search.trim() }),
      ...(draft.levels.length > 0 && { severityLevels: draft.levels }),
      ...(draft.services.length > 0 && { serviceNames: draft.services }),
      ...(draft.filters.length > 0 && { filterGroup: draft.filters }),
    },
    trigger: {
      operator: draft.operator,
      threshold: Math.max(0, Math.round(Number(draft.threshold) || 0)),
      windowMinutes: minutes,
      datapoints: Math.max(1, Math.round(Number(draft.datapoints) || 1)),
      periods: Math.max(1, Math.round(Number(draft.periods) || 1)),
      everyMinutes: isOften(minutes) ? 2 : 15,
    },
  }
}

/** Why the limits cannot work, or null. */
export function problemOf({ threshold, datapoints, periods, operator }: Draft): string | null {
  const limit = Number(threshold)
  if (threshold.trim() === '' || !Number.isInteger(limit) || limit < 0) return 'The number of logs must be 0 or more.'
  if (operator === 'below' && limit === 0) return 'There are never fewer than 0 logs.'
  const [bad, all] = [Number(datapoints), Number(periods)]
  if (!Number.isInteger(all) || all < 1 || all > 10) return 'Look at 1 to 10 checks.'
  if (!Number.isInteger(bad) || bad < 1 || bad > all) return 'There cannot be more bad checks than checks.'
  return null
}

export function toInput(draft: Draft, insight: number, old: Alert | null): AlertInput {
  const logs = toLogsAlert(draft)
  const { trigger } = logs
  // Over several checks the query counts the bad ones, and else the logs.
  const isCounted = trigger.periods > 1
  const bounds = isCounted
    ? { lower: null, upper: trigger.datapoints - 1 }
    : trigger.operator === 'above'
      ? { lower: null, upper: trigger.threshold }
      : { lower: trigger.threshold, upper: null }
  return {
    insight,
    name: draft.name.trim(),
    subscribed_users: draft.people,
    condition: { type: 'absolute_value' },
    threshold: { configuration: { type: 'absolute', bounds } },
    config: {
      ...old?.config,
      type: 'HogQLAlertConfig',
      once: true,
      cooldown_minutes: Number(draft.cooldown) || 0,
      notify_on_end: draft.tellEnd,
      logs,
    },
    detector_config: null,
    calculation_interval: isOften(trigger.windowMinutes) ? 'real_time' : 'every_15_minutes',
    schedule_start_time: null,
    schedule_restriction: draft.quietFrom && draft.quietTo ? { blocked_windows: [{ start: draft.quietFrom, end: draft.quietTo }] } : null,
    skip_weekend: draft.skipWeekend,
    enabled: old?.enabled ?? true,
  }
}

/** `More than 100 logs in 5 minutes, in 2 of 3 checks` */
export function describeTrigger({ operator, threshold, windowMinutes, datapoints, periods }: Trigger): string {
  const window = WINDOWS.find(({ value }) => value === String(windowMinutes))?.label ?? `${windowMinutes} minutes`
  const checks = periods > 1 ? `, in ${datapoints} of ${periods} checks` : ''
  return `${operator === 'above' ? 'More' : 'Fewer'} than ${threshold} logs in ${window}${checks}`
}

/** All of the project, as the server does not know which are on logs. */
export const logAlertsQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...alertsKey(teamId), 'logs'],
    queryFn: async ({ signal }) => {
      const page = await request<Page<Alert>>('GET', alertsPath(teamId), { query: { limit: 500 }, signal })
      return page.results.filter((alert) => logsOf(alert) !== null)
    },
    refetchInterval: 60_000,
  })

/** One alert with its checks of the last day. */
export const dayQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...alertsKey(teamId), 'day', id],
    queryFn: ({ signal }) =>
      request<Alert>('GET', projectPath(teamId, `alerts/${encodeURIComponent(id)}/`), {
        query: { checks_limit: 500, checks_date_from: '-24h' },
        signal,
      }),
    refetchInterval: 120_000,
  })
