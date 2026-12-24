import { expect, test } from 'vitest'

import type { Subscription } from './api'
import { subscriptionProblems, toSubscriptionInput, toSubscriptionValues, withFrequency } from './subscription-values'
import { difference } from './values'

const ZONE = 'Europe/Berlin'
const stored: Subscription = {
  id: 1,
  resource_type: 'insight',
  insight: 3,
  insight_short_id: 'abc',
  dashboard: null,
  resource_name: 'Visits',
  dashboard_export_insights: [],
  title: 'Weekly',
  target_type: 'slack',
  target_value: 'https://hooks.slack.com',
  message: null,
  frequency: 'weekly',
  interval: 1,
  byweekday: ['monday'],
  bysetpos: null,
  start_date: '2026-07-06T07:00:00.000Z',
  summary: 'sent every week on monday',
  next_delivery_date: null,
  enabled: true,
  moved_note: null,
  needs_address: false,
  created_by: null,
  created_at: '2026-07-01T07:00:00Z',
}

test('one that nobody has changed sends nothing', () => {
  const before = toSubscriptionInput(toSubscriptionValues(stored, 'me@example.com', ZONE), ZONE)
  expect(before.start_date).toBe(stored.start_date)
  const later = { ...toSubscriptionValues(stored, 'me@example.com', ZONE), time: '10:30' }
  expect(difference(toSubscriptionInput(later, ZONE), before)).toEqual({ start_date: '2026-07-06T08:30:00.000Z' })
})

test('the days follow the frequency', () => {
  const weekly = toSubscriptionValues(null, 'me@example.com', ZONE)
  const monthly = withFrequency(weekly, { frequency: 'monthly' })
  expect(toSubscriptionInput(monthly, ZONE)).toMatchObject({ byweekday: ['monday'], bysetpos: 1 })
  const daily = withFrequency(monthly, { frequency: 'daily' })
  // Every day of the week is no condition.
  expect(daily.days).toHaveLength(7)
  expect(toSubscriptionInput(daily, ZONE)).toMatchObject({ byweekday: null, bysetpos: null })
  expect(withFrequency(daily, { interval: 3 }).days).toEqual([])
})

test('says what is missing on each step', () => {
  const values = { ...toSubscriptionValues(null, 'me@example.com', ZONE), source: 3, title: 'Weekly' }
  expect(subscriptionProblems(values)).toEqual({ content: undefined, delivery: undefined, schedule: undefined, review: undefined })
  expect(subscriptionProblems({ ...values, title: ' ' }).content).toBe('Enter a subscription name.')
  expect(subscriptionProblems({ ...values, recipients: ['ada'] }).delivery).toBe('"ada" is not an e-mail address.')
  expect(subscriptionProblems({ ...values, target: 'teams', webhook: 'teams' }).delivery).toMatch(/must start with/)
  expect(subscriptionProblems({ ...values, days: [] }).schedule).toMatch(/at least one delivery day/)
  const kept = { target: 'slack' as const, host: 'https://hooks.slack.com' }
  expect(subscriptionProblems(toSubscriptionValues(stored, '', ZONE), kept).delivery).toBeUndefined()
})
