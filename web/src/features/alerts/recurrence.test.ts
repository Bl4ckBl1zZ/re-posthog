import { describe, expect, test } from 'vitest'

import { dayGroup, describeRecurrence, nextDelivery, type Recurrence } from './recurrence'

const ZONE = 'Europe/Berlin'
// A Thursday, 12:00 in Berlin.
const NOW = new Date('2026-12-24T11:00:00Z')
const rule = (change: Partial<Recurrence>): Recurrence => ({
  frequency: 'weekly',
  interval: 1,
  byweekday: ['monday'],
  bysetpos: null,
  start_date: '2026-12-24T08:00:00Z',
  ...change,
})

describe('the next delivery', () => {
  test.each([
    ['next Monday', {}, '2026-12-28T08:00:00.000Z'],
    ['the same day, later', { byweekday: ['thursday'], start_date: '2026-12-24T17:00:00Z' }, '2026-12-24T17:00:00.000Z'],
    ['two weeks after the first', { interval: 2, byweekday: ['monday'] }, '2027-01-04T08:00:00.000Z'],
    ['every third day', { frequency: 'daily', interval: 3, byweekday: null }, '2026-12-27T08:00:00.000Z'],
    ['the first Monday of a month', { frequency: 'monthly', bysetpos: 1 }, '2027-01-04T08:00:00.000Z'],
    ['the last Monday of a month', { frequency: 'monthly', bysetpos: -1 }, '2026-12-28T08:00:00.000Z'],
    ['the same date of a month', { frequency: 'monthly', byweekday: null }, '2027-01-24T08:00:00.000Z'],
    ['once in a year', { frequency: 'yearly', byweekday: null }, '2027-12-24T08:00:00.000Z'],
  ] satisfies [string, Partial<Recurrence>, string][])('%s', (_, change, expected) => {
    expect(nextDelivery(rule(change), ZONE, NOW)?.toISOString()).toBe(expected)
  })

  test('stays at the time of the clock in summer', () => {
    const found = nextDelivery(rule({}), ZONE, new Date('2027-03-28T12:00:00Z'))
    expect(found?.toISOString()).toBe('2027-03-29T07:00:00.000Z')
  })
})

test('is told in words', () => {
  expect(describeRecurrence(rule({}), ZONE)).toBe('Every week on Monday at 09:00')
  expect(describeRecurrence(rule({ interval: 2, byweekday: ['monday', 'friday'] }), ZONE)).toBe('Every 2 weeks on Monday and Friday at 09:00')
  expect(describeRecurrence(rule({ frequency: 'monthly', bysetpos: -1 }), ZONE)).toBe('Every month on the last Monday at 09:00')
  expect(describeRecurrence(rule({ frequency: 'monthly', byweekday: null }), ZONE)).toBe('Every month on day 24 at 09:00')
  expect(dayGroup(['monday', 'tuesday', 'wednesday', 'thursday', 'friday'])).toBe('weekday')
})
