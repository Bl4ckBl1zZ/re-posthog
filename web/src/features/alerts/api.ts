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
  { value: 'real_time', label: 'Every 2 minutes' },
  { value: 'every_15_minutes', label: 'Every 15 minutes' },
  { value: 'hourly', label: 'Every hour' },
  { value: 'daily', label: 'Every day' },
  { value: 'weekly', label: 'Every week' },
  { value: 'monthly', label: 'Every month' },
] as const
export type CheckInterval = (typeof INTERVALS)[number]['value']

export type DetectorKind = 'zscore' | 'mad' | 'iqr'

export interface Threshold {
  configuration: { type: 'absolute' | 'percentage'; bounds?: { lower?: number | null; upper?: number | null } | null }
}

export interface Detector {
  type: DetectorKind
  threshold?: number | null
  window?: number | null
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
  triggered_metadata: { breaches?: string[] } | null
  deliveries: Delivery[]
}

export interface Alert extends Omit<AlertInput, 'insight' | 'subscribed_users'> {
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

export const createAlert = (teamId: number, body: AlertInput) => request<Alert>('POST', alertsPath(teamId), { body })
/** `snoozed_until` is a time or a length such as `2h`. Null ends it. */
export const updateAlert = (teamId: number, id: string, body: Partial<AlertInput> & { snoozed_until?: string | null }) =>
  request<Alert>('PATCH', alertPath(teamId, id), { body })
export const deleteAlert = (teamId: number, id: string) => request<unknown>('DELETE', alertPath(teamId, id))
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
  body: { type: DestinationType; webhook_url: string; replaces?: string },
) =>
  request<unknown>('POST', alertPath(teamId, id, 'destinations/'), { body })
export const removeDestination = (teamId: number, id: string, destination: string) =>
  request<unknown>('POST', alertPath(teamId, id, 'destinations/delete/'), { body: { destination_ids: [destination] } })

export const FREQUENCIES = [
  { value: 'daily', label: 'Days' },
  { value: 'weekly', label: 'Weeks' },
  { value: 'monthly', label: 'Months' },
  { value: 'yearly', label: 'Years' },
] as const
export type Frequency = (typeof FREQUENCIES)[number]['value']
export type TargetType = 'email' | 'slack'

export interface SubscriptionInput {
  insight?: number
  dashboard?: number
  /** Up to 6 of the dashboard. Without any, the first ones are sent. */
  dashboard_export_insights: number[]
  title: string
  target_type: TargetType
  /** Addresses with commas between them, or that of a Slack webhook. The server shows only its host. */
  target_value: string
  frequency: Frequency
  interval: number
  byweekday: string[] | null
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
export const deliveriesQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: [...subscriptionsKey(teamId), 'deliveries', id],
    queryFn: ({ signal }) =>
      request<Page<SubscriptionDelivery>>('GET', subscriptionPath(teamId, id, 'deliveries/'), {
        query: { limit: 50 },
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
