import { expect, test } from 'vitest'

import { addMonths, DATE_PRESETS, daysOfRange, describeDateRange, parseRolling, resolveDay, todayIn } from './date-range'

test.each([
  ['-7d', null, 'Last 7 days'],
  ['-1mStart', '-1mEnd', 'Last month'],
  ['-3w', null, 'Last 3 weeks'],
  ['-1M', null, 'Last 1 minute'],
  ['-2m', null, 'Last 2 months'],
  ['all', null, 'All time'],
  ['2026-12-01', null, 'Since 1 Dec 2026'],
  ['2026-12-01', '2026-12-24', '1 Dec 2026 – 24 Dec 2026'],
  ['2026-12-01T00:00:00+13:00', '2026-12-01', '1 Dec 2026'],
  ['2026-12-01T14:30:00', null, 'Since 1 Dec 2026, 14:30'],
  ['2026-12-01T14:30:00', '2026-12-01T16:00:00', '1 Dec 2026, 14:30 – 16:00'],
  ['2026-12-01T14:30:00', '2026-12-02T09:00:00', '1 Dec 2026, 14:30 – 2 Dec 2026, 09:00'],
])('describes %s to %s', (date_from, date_to, text) => {
  expect(describeDateRange({ date_from, date_to })).toBe(text)
})

test('has a different name for each preset', () => {
  expect(new Set(DATE_PRESETS.map(describeDateRange)).size).toBe(DATE_PRESETS.length)
})

test('only plain relative values are rolling', () => {
  expect(parseRolling('-30d')).toEqual({ count: 30, unit: 'd' })
  for (const value of ['dStart', '-1dStart', 'all', '2026-12-01', null]) expect(parseRolling(value)).toBeNull()
})

test('today depends on the time zone', () => {
  const now = new Date('2026-12-22T23:30:00Z')
  expect(todayIn('UTC', now)).toBe('2026-12-22')
  expect(todayIn('Asia/Tokyo', now)).toBe('2026-12-23')
})

// 24 December 2026 is a Thursday.
test.each([
  ['dStart', 0, '2026-12-24'],
  ['-7d', 0, '2026-12-17'],
  ['wStart', 0, '2026-12-20'],
  ['wStart', 1, '2026-12-21'],
  ['-1wEnd', 1, '2026-12-20'],
  ['-1mStart', 0, '2026-11-01'],
  ['-1mEnd', 0, '2026-11-30'],
  ['qStart', 0, '2026-10-01'],
  ['yStart', 0, '2026-01-01'],
  ['-1h', 0, null],
  ['all', 0, null],
] as const)('%s with weeks from day %i is %s', (value, weekStart, day) => {
  expect(resolveDay(value, '2026-12-24', weekStart)).toBe(day)
})

test('months end where they end', () => {
  expect(addMonths('2026-01-31', 1)).toBe('2026-02-28')
  expect(addMonths('2026-12-15', 1)).toBe('2027-01-15')
  expect(daysOfRange({ date_from: '-1mStart', date_to: '-1mEnd' }, '2026-12-24')).toBe('1 Nov 2026 – 30 Nov 2026')
  expect(daysOfRange({ date_from: 'all', date_to: null }, '2026-12-24')).toBeUndefined()
})
