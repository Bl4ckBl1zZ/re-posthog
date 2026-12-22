import { expect, test } from 'vitest'

import { DATE_PRESETS, describeDateRange, parseRolling, todayIn } from './date-range'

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
