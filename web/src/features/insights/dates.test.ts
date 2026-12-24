import { expect, test } from 'vitest'

import { clockOf, describeEarlier, describeResolved, leftOut, resolveCompared, resolveRange, toDay, weeksOf } from './dates'

const now = new Date('2026-12-24T15:30:00Z')
const shown = (date_from: string, date_to: string | null = null) => {
  const range = resolveRange({ date_from, date_to }, now)
  return range && describeResolved(range)
}

test('says which dates a range means', () => {
  expect(shown('-7d')).toBe('17 Dec 2026 – 24 Dec 2026')
  expect(shown('-1dStart', '-1dEnd')).toBe('23 Dec 2026')
  expect(shown('-1mStart', '-1mEnd')).toBe('1 Nov 2026 – 30 Nov 2026')
  expect(shown('wStart')).toBe('21 Dec 2026 – 24 Dec 2026')
  expect(shown('-1h')).toBe('24 Dec 2026, 14:30 – 24 Dec 2026, 15:30')
  expect(shown('2026-12-01', '2026-12-05')).toBe('1 Dec 2026 – 5 Dec 2026')
  expect(shown('all')).toBeNull()
  expect(shown('nonsense')).toBeNull()
})

test('a month before the end of a longer one is its last day', () => {
  const range = resolveRange({ date_from: '-1m', date_to: null }, new Date('2026-03-31T12:00:00Z'))
  expect(range && toDay(range.from)).toBe('2026-02-28')
})

test('and which ones a comparison means', () => {
  const range = resolveRange({ date_from: '-7d', date_to: null }, now)!
  expect(describeResolved(resolveCompared(range, '-1w')!)).toBe('10 Dec 2026 – 17 Dec 2026')
  expect(toDay(resolveCompared(range, undefined)!.to)).toBe('2026-12-16')
  expect(resolveCompared(range, 'soon')).toBeNull()
  expect(describeEarlier('-3w')).toBe('3 weeks earlier')
  expect(describeEarlier('-1y')).toBe('1 year earlier')
})

test('days are those of the project', () => {
  expect(toDay(clockOf('Asia/Tokyo', new Date('2026-12-24T20:00:00Z')))).toBe('2026-12-25')
})

test('a calendar begins with the first day of the week', () => {
  const weeks = weeksOf(2026, 11)
  expect(toDay(weeks[0]![0]!)).toBe('2026-11-30')
  expect(weeks.every((week) => week.length === 7)).toBe(true)
  expect(toDay(weeksOf(2026, 11, 0)[0]![0]!)).toBe('2026-11-29')
})

test('says what does not count', () => {
  expect(leftOut(undefined)).toEqual([])
  expect(leftOut({ daysOfWeek: [1, 2, 3, 4, 5] })).toEqual(['Excluding weekends'])
  expect(leftOut({ daysOfWeek: [6, 7] })).toEqual(['Excluding weekdays'])
  expect(leftOut({ daysOfWeek: [1, 2, 3, 4, 5, 6], excludeIncompletePeriods: true })).toEqual(['Excluding Sun', 'Incomplete periods excluded'])
})
