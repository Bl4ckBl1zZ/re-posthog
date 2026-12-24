import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { ImportLoss } from '@/features/insights/loss'

// The settings inside an alert are JSON for the server's own description, so the types are here.

interface Person {
  id: number
  uuid: string
  first_name: string
  email: string
}

export type AlertState = 'Firing' | 'Not firing' | 'Errored' | 'Snoozed'
export type Condition = 'absolute_value' | 'relative_increase' | 'relative_decrease'

export const INTERVALS = [
  { value: 'real_time', label: 'Real time', phrase: '2 minutes', minutes: 2 },
  { value: 'every_15_minutes', label: 'Every 15 minutes', phrase: '15 minutes', minutes: 15 },
  { value: 'hourly', label: 'Hourly', phrase: 'hour', minutes: 60 },
  { value: 'daily', label: 'Daily', phrase: 'day', minutes: 1440 },
  { value: 'weekly', label: 'Weekly', phrase: 'week', minutes: 10_080 },
  { value: 'monthly', label: 'Monthly', phrase: 'month', minutes: 43_200 },
] as const
export type CheckInterval = (typeof INTERVALS)[number]['value']
export const intervalOf = (value: CheckInterval) => INTERVALS.find((one) => one.value === value) ?? INTERVALS[3]

export type DetectorKind = 'zscore' | 'mad' | 'iqr'

export interface Threshold {
  configuration: { type: 'absolute' | 'percentage'; bounds?: { lower?: number | null; upper?: number | null } | null }
}

export interface Detector {
  type: DetectorKind
  threshold?: number | null
  window?: number | null
  /** Of `iqr`: how many ranges away from the usual values is still usual. */
  multiplier?: number | null
  preprocessing?: { diffs_n?: number | undefined; smooth_n?: number | undefined } | null
}

/** Settings that depend on the kind of insight, in PostHog's format. Unknown ones are kept. */
export type AlertConfig = { type: string } & Record<string, unknown>

/** What can be sent to make or change an alert. */
export interface AlertInput {
  insight: number
  name: string
  /** UUIDs. */
  subscribed_users: string[]
  condition: { type: Condition }
  threshold: Threshold | null
  config: AlertConfig | null
  detector_config: Detector | null
  calculation_interval: CheckInterval
  /** `HH:MM` in the time zone of the project. */
  schedule_start_time: string | null
  schedule_restriction: { blocked_windows: { start: string; end: string }[] } | null
  skip_weekend: boolean
  enabled: boolean
  /** Complete periods that are left out, as their data can come late. */
  evaluation_delay_intervals?: number
  /** Only with a new one: chats and webhooks that it tells from the start. */
  destinations?: NewDestination[]
}

export interface NewDestination {
  type: DestinationType
  webhook_url: string
}

export interface Delivery {
  channel: string
  display_label: string
  /** `accepted`, `waiting`, `sending`, `failed`, `unknown` or `skipped`. */
  status: string
  at: string | null
  error: string | null
}

export interface AlertCheck {
  id: string
  created_at: string
  calculated_value: number | null
  state: AlertState
  error: { message?: string } | null
  /** The last one is that of the value that was judged. */
  anomaly_scores?: number[] | null
  targets_notified?: boolean
  triggered_metadata: { breaches?: string[]; breaching_rows?: { label: string; value: number }[]; breaching_row_count?: number } | null
  deliveries: Delivery[]
}

export interface Alert extends Omit<AlertInput, 'insight' | 'subscribed_users' | 'destinations'> {
  id: string
  insight: { id: number; short_id: string; name: string; import_loss?: ImportLoss }
  insight_display_name: string
  subscribed_users: Person[]
  created_by: Person | null
  created_at: string
  destination_count: number
  state: AlertState
  last_value: number | null
  last_checked_at: string | null
  last_notified_at: string | null
  next_check_at: string | null
  snoozed_until: string | null
  checks: AlertCheck[]
  checks_total?: number
  /** Why one that was moved from PostHog is off, and what to do. */
  moved_note: string | null
}

export const DESTINATIONS = [
  { value: 'slack', label: 'Slack' },
  { value: 'discord', label: 'Discord' },
  { value: 'teams', label: 'Microsoft Teams' },
  { value: 'webhook', label: 'Webhook' },
] as const
export type DestinationType = (typeof DESTINATIONS)[number]['value']

export interface Destination {
  id: string
  type: DestinationType
  /** Without the path, which is a secret. */
  webhook_url: string
  /** It came from PostHog, `webhook_url` is the channel there, and it gets nothing without an address. */
  needs_address: boolean
}

const alertPath = (teamId: number, id: string, rest = '') => projectPath(teamId, `alerts/${encodeURIComponent(id)}/${rest}`)

export const alertsKey = (teamId: number) => ['alerts', teamId]
export const alertsPath = (teamId: number) => projectPath(teamId, 'alerts/')

export const alertQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...alertsKey(teamId), 'one', id],
    queryFn: ({ signal }) => request<Alert>('GET', alertPath(teamId, id), { query: { checks_limit: 50 }, signal }),
    refetchInterval: 60_000,
  })

/** All of one insight, for its button, its dialog and the lines in its chart. */
export const insightAlertsQuery = (teamId: number, insight: number) =>
  queryOptions({
    queryKey: [...alertsKey(teamId), 'insight', insight],
    queryFn: async ({ signal }) => (await request<Page<Alert>>('GET', alertsPath(teamId), { query: { insight, limit: 100 }, signal })).results,
    staleTime: 60_000,
  })

/** The insight itself, by its number. */
export const watchedInsightQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: ['insights', teamId, 'watched', id],
    queryFn: ({ signal }) => request<Source & { short_id: string }>('GET', projectPath(teamId, `insights/${id}/`), { signal }),
  })

export interface SimulationInput {
  insight: number
  detector_config: Detector
  series_index?: number
  date_from?: string
}
interface SimulatedSeries {
  data: number[]
  dates: string[]
  /** `null` where there are not enough values before. */
  scores: (number | null)[]
  triggered_indices: number[]
  triggered_dates: string[]
  total_points: number
  anomaly_count: number
}
export interface Simulation extends SimulatedSeries {
  interval: string | null
  /** Each value by itself, if the insight has a breakdown. */
  breakdown_results: (SimulatedSeries & { label: string })[] | null
}
/** What these settings would have found in the past. Saves nothing. */
export const simulateAlert = (teamId: number, body: SimulationInput) =>
  request<Simulation>('POST', projectPath(teamId, 'alerts/simulate/'), { body })

export const createAlert = (teamId: number, body: AlertInput) => request<Alert>('POST', alertsPath(teamId), { body })
/** `snoozed_until` is a time or a length such as `2h`. Null ends it. */
export const updateAlert = (teamId: number, id: string, body: Partial<AlertInput> & { snoozed_until?: string | null }) =>
  request<Alert>('PATCH', alertPath(teamId, id), { body })
/** Made by the page of logs, which keeps its own form in the settings and an insight that only this alert uses. */
export const isOnLogs = ({ config }: Pick<Alert, 'config'>) => typeof config?.logs === 'object' && config.logs !== null

export async function deleteAlert(teamId: number, alert: Alert): Promise<void> {
  await request<unknown>('DELETE', alertPath(teamId, alert.id))
  if (!isOnLogs(alert)) return
  // The alert is gone, and an insight that stays does no harm.
  await request('PATCH', projectPath(teamId, `insights/${alert.insight.id}/`), { body: { deleted: true } }).catch(() => undefined)
}
export const testAlert = (teamId: number, id: string) =>
  request<{ failed_delivery_channels: string[] }>('POST', alertPath(teamId, id, 'test-delivery/'))

export const destinationsQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...alertsKey(teamId), 'destinations', id],
    queryFn: ({ signal }) => request<Destination[]>('GET', alertPath(teamId, id, 'destinations/'), { signal }),
  })
export const addDestination = (
  teamId: number,
  id: string,
  body: NewDestination & { replaces?: string },
) =>
  request<unknown>('POST', alertPath(teamId, id, 'destinations/'), { body })
export const removeDestination = (teamId: number, id: string, destination: string) =>
  request<unknown>('POST', alertPath(teamId, id, 'destinations/delete/'), { body: { destination_ids: [destination] } })

export const FREQUENCIES = [
  { value: 'daily', label: 'day' },
  { value: 'weekly', label: 'week' },
  { value: 'monthly', label: 'month' },
  { value: 'yearly', label: 'year' },
] as const
export type Frequency = (typeof FREQUENCIES)[number]['value']
export const CHANNELS = [
  { value: 'email', label: 'Email' },
  { value: 'slack', label: 'Slack' },
  { value: 'teams', label: 'Microsoft Teams' },
] as const
export type TargetType = (typeof CHANNELS)[number]['value']
export const channelLabel = (type: string) => CHANNELS.find(({ value }) => value === type)?.label ?? type

export interface SubscriptionInput {
  insight?: number
  dashboard?: number
  /** Up to 6 of the dashboard. Without any, the first ones are sent. */
  dashboard_export_insights: number[]
  title: string
  target_type: TargetType
  /** Addresses with commas between them, or that of a webhook. The server shows only its host. */
  target_value: string
  /** Of the person who makes it, above the results. */
  message: string | null
  frequency: Frequency
  interval: number
  byweekday: string[] | null
  /** Which of these days in a month: 1 is the first, -1 the last. */
  bysetpos: number | null
  start_date: string
  enabled: boolean
  send_test_now: boolean
}

export interface Subscription extends Omit<SubscriptionInput, 'insight' | 'dashboard' | 'title' | 'send_test_now'> {
  id: number
  resource_type: 'insight' | 'dashboard'
  insight: number | null
  insight_short_id: string | null
  dashboard: number | null
  resource_name: string | null
  title: string | null
  /** Such as `sent every week on monday`. */
  summary: string
  next_delivery_date: string | null
  /** Why one that was moved from PostHog is off, and what to do. */
  moved_note: string | null
  /** `target_value` is the channel at PostHog, and nothing can be sent without an address. */
  needs_address: boolean
  created_by: Person | null
  created_at: string
}

export interface SubscriptionDelivery {
  id: string
  scheduled_at: string | null
  finished_at: string | null
  target_type: string
  target_value: string
  /** `scheduled`, `manual` or `subscription_update`. */
  trigger_type: string
  status: 'starting' | 'completed' | 'failed' | 'skipped'
  recipient_results: { recipient: string; status: string; error: string | null }[]
  error: { message?: string } | null
  created_at: string
}

const subscriptionPath = (teamId: number, id: number, rest = '') => projectPath(teamId, `subscriptions/${id}/${rest}`)

export const subscriptionsKey = (teamId: number) => ['subscriptions', teamId]
export const subscriptionsPath = (teamId: number) => projectPath(teamId, 'subscriptions/')

export const subscriptionQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: [...subscriptionsKey(teamId), 'one', id],
    queryFn: ({ signal }) => request<Subscription>('GET', subscriptionPath(teamId, id), { signal }),
  })
/** Those of one insight or dashboard, for its button and dialog. */
export const subscriptionsOfQuery = (teamId: number, kind: 'insight' | 'dashboard', id: number) =>
  queryOptions({
    queryKey: [...subscriptionsKey(teamId), kind, id],
    queryFn: async ({ signal }) =>
      (await request<Page<Subscription>>('GET', subscriptionsPath(teamId), { query: { [kind]: id, limit: 100 }, signal })).results,
    staleTime: 60_000,
  })
/** On one page of the history. */
export const DELIVERIES = 50
export const deliveriesQuery = (teamId: number, id: number, status?: SubscriptionDelivery['status'], offset = 0) =>
  queryOptions({
    queryKey: [...subscriptionsKey(teamId), 'deliveries', id, status, offset],
    queryFn: ({ signal }) =>
      request<Page<SubscriptionDelivery>>('GET', subscriptionPath(teamId, id, 'deliveries/'), {
        query: { limit: DELIVERIES, offset, ...(status && { status }) },
        signal,
      }),
    // One that was asked for shows up here within seconds.
    refetchInterval: ({ state }) => (state.data?.results.some(({ status }) => status === 'starting') ? 3000 : 60_000),
  })

export const createSubscription = (teamId: number, body: SubscriptionInput) =>
  request<Subscription>('POST', subscriptionsPath(teamId), { body })
export const updateSubscription = (
  teamId: number,
  id: number,
  body: Partial<SubscriptionInput> & { deleted?: boolean },
) => request<Subscription>('PATCH', subscriptionPath(teamId, id), { body })
export const testSubscription = (teamId: number, id: number) =>
  request<unknown>('POST', subscriptionPath(teamId, id, 'test-delivery/'))

export interface Source {
  id: number
  name: string
  short_id?: string
  /** Of an insight. */
  query?: Record<string, unknown> | null
}

/** Insights or dashboards to choose from. */
export const sourcesQuery = (teamId: number, kind: 'insight' | 'dashboard', search: string) =>
  queryOptions({
    queryKey: ['alert-sources', teamId, kind, search],
    queryFn: async ({ signal }) => {
      const query = { limit: 50, ...(search !== '' && { search }) }
      return (await request<Page<Source>>('GET', projectPath(teamId, `${kind}s/`), { query, signal })).results
    },
  })
