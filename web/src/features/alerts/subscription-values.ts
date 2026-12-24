import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import { addressProblem } from './address'
import type { Frequency, Subscription, SubscriptionInput, TargetType } from './api'
import { hasDays, WEEKDAYS } from './recurrence'

export interface SubscriptionValues {
  title: string
  kind: 'insight' | 'dashboard'
  source: number | null
  target: TargetType
  recipients: string[]
  /** Address of a webhook. Of a stored one it is only the host. */
  webhook: string
  message: string
  frequency: Frequency
  interval: number
  days: string[]
  /** Of the days in a month. `null` is the same date as the first one. */
  position: number | null
  /** The first date, `2026-12-24`, and the time of all of them, in the time zone of the project. */
  date: string
  time: string
  /** Of a dashboard. Without any, the first ones are sent. */
  insights: string[]
}

/** As on the server. */
export const MAX_INSIGHTS = 6

export function toSubscriptionValues(subscription: Subscription | null, email: string, zone: string, now = new Date()): SubscriptionValues {
  const start = toLocalInput(subscription?.start_date ?? now, zone)
  const target = subscription?.target_type ?? 'email'
  const frequency = subscription?.frequency ?? 'weekly'
  const own = WEEKDAYS[(new Date(`${start.slice(0, 10)}T00:00:00Z`).getUTCDay() + 6) % 7]!
  return {
    title: subscription?.title ?? '',
    kind: subscription?.resource_type ?? 'insight',
    source: subscription?.insight ?? subscription?.dashboard ?? null,
    target,
    recipients: subscription ? (target === 'email' ? subscription.target_value.split(',').filter(Boolean) : []) : [email],
    webhook: subscription && target !== 'email' ? subscription.target_value : '',
    message: subscription?.message ?? '',
    frequency,
    interval: subscription?.interval ?? 1,
    // Without days, one for each week comes on that of the first one, and one for each day on all.
    days: subscription
      ? (subscription.byweekday ?? (frequency === 'weekly' ? [own] : frequency === 'daily' && subscription.interval === 1 ? [...WEEKDAYS] : []))
      : ['monday'],
    position: subscription?.bysetpos ?? null,
    date: start.slice(0, 10),
    time: subscription ? start.slice(11, 16) : '09:00',
    insights: (subscription?.dashboard_export_insights ?? []).map(String),
  }
}

/** The days that go with another way to repeat. */
export function withFrequency(values: SubscriptionValues, next: Partial<Pick<SubscriptionValues, 'frequency' | 'interval'>>): SubscriptionValues {
  const { frequency, interval } = { ...values, ...next }
  const changed = { ...values, frequency, interval }
  if (frequency === 'monthly') {
    return values.frequency === 'monthly' ? changed : { ...changed, days: ['monday'], position: 1 }
  }
  if (!hasDays(frequency, interval)) return { ...changed, days: [], position: null }
  const isOther = values.frequency !== frequency || !hasDays(values.frequency, values.interval)
  return { ...changed, position: null, days: isOther ? (frequency === 'daily' ? [...WEEKDAYS] : ['monday']) : values.days }
}

export function toSubscriptionInput(values: SubscriptionValues, zone: string): Omit<SubscriptionInput, 'enabled' | 'send_test_now'> {
  const days = values.days.length > 0 && !(values.frequency === 'daily' && values.days.length === 7) ? values.days : null
  return {
    title: values.title.trim(),
    ...(values.source !== null && { [values.kind]: values.source }),
    dashboard_export_insights: values.kind === 'dashboard' ? values.insights.map(Number) : [],
    target_type: values.target,
    target_value: values.target === 'email' ? values.recipients.join(',') : values.webhook.trim(),
    message: values.message.trim() || null,
    frequency: values.frequency,
    interval: values.interval,
    byweekday: days,
    bysetpos: values.frequency === 'monthly' && days ? values.position : null,
    // Not while somebody types, when there is nothing to send yet.
    start_date: values.date !== '' && values.time !== '' ? fromLocalInput(`${values.date}T${values.time}`, zone).toISOString() : '',
  }
}

export type SubscriptionStep = 'content' | 'delivery' | 'schedule' | 'review'

/** The webhook that is saved: only its host is known, and it stays if nobody types another one. */
export interface StoredWebhook {
  target: TargetType
  host: string
}

/** What is missing on each step. */
export function subscriptionProblems(values: SubscriptionValues, stored?: StoredWebhook): Record<SubscriptionStep, string | undefined> {
  const wrong = values.recipients.find((address) => !/^[^\s@,;]+@[^\s@,;]+$/.test(address))
  const delivery = () => {
    if (values.target !== 'email') {
      const isStored = stored?.target === values.target && stored.host === values.webhook
      return isStored ? undefined : addressProblem(values.webhook)
    }
    if (values.recipients.length === 0) return 'Choose a recipient.'
    return wrong === undefined ? undefined : `"${wrong}" is not an e-mail address.`
  }
  return {
    content:
      values.source === null
        ? `Choose ${values.kind === 'insight' ? 'an insight' : 'a dashboard'}.`
        : values.title.trim() === ''
          ? 'Enter a subscription name.'
          : values.insights.length > MAX_INSIGHTS
            ? `Choose at most ${MAX_INSIGHTS} insights.`
            : undefined,
    delivery: delivery(),
    schedule:
      values.time === '' || values.date === '' || (hasDays(values.frequency, values.interval) && values.days.length === 0)
        ? 'Choose a delivery time and at least one delivery day.'
        : undefined,
    review: undefined,
  }
}
