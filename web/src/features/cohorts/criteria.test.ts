import { expect, test } from 'vitest'

import { type BehaviourCriterion, isReady, newCriterion, problemOf, toGroups, withBehaviour } from './criteria'

test('reads the forms that are stored', () => {
  const person = { type: 'person', key: 'plan', operator: 'exact', value: ['pro'] }
  const flat = { properties: { type: 'AND', values: [person] } }
  expect(toGroups(flat)).toEqual({ type: 'OR', values: [{ type: 'AND', values: [person] }] })
  const mixed = { properties: { type: 'AND', values: [person, { type: 'OR', values: [person] }] } }
  expect(toGroups(mixed)?.values.map(({ type }) => type)).toEqual(['AND', 'OR'])
  const old = { type: 'behavioral', value: 'performed_event_multiple_times', key: 'a', event_type: 'events' }
  expect(toGroups({ properties: { type: 'OR', values: [old] } })?.values[0]?.values[0]).toMatchObject({
    value: 'performed_event_multiple',
  })
  const deep = { type: 'OR', values: [{ type: 'AND', values: [{ type: 'OR', values: [person] }] }] }
  expect(toGroups({ properties: deep })).toBeUndefined()
  expect(toGroups({})).toEqual({ type: 'OR', values: [] })
})

test('keeps what fits when the behaviour changes, and says what is missing', () => {
  const start: BehaviourCriterion = { ...newCriterion(), key: 'buy', negation: true, explicit_datetime: '-7d' }
  expect(problemOf(newCriterion())).toBe('Choose an event or action.')
  expect(problemOf(start)).toBeUndefined()
  const many = withBehaviour(start, 'performed_event_multiple')
  expect(many).toMatchObject({ key: 'buy', negation: true, explicit_datetime: '-7d', operator: 'gte', operator_value: 2 })
  expect(problemOf({ ...many, operator_value: '' })).toBe('Say how many times.')
  const stopped = withBehaviour(many, 'stopped_performing_event')
  expect(stopped.explicit_datetime).toBeUndefined()
  expect(problemOf(stopped)).toBeUndefined()
  expect(problemOf({ ...stopped, seq_time_value: 5, seq_time_interval: 'week' as const })).toMatch(/shorter/)
  expect(problemOf(withBehaviour(start, 'performed_event_sequence'))).toBe('Choose what comes after it.')
  expect(problemOf({ ...withBehaviour(start, 'performed_event_regularly'), min_periods: 9 })).toMatch(/not that many/)
  expect(isReady({ type: 'OR', values: [] })).toBe(false)
  expect(isReady({ type: 'OR', values: [{ type: 'AND', values: [start] }] })).toBe(true)
})
