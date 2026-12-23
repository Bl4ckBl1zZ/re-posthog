import { expect, test } from 'vitest'

import { formatDateTime, formatRelative, plural } from './format'

const NOW = Date.parse('2026-12-22T12:00:00Z')

test.each([
  ['2026-12-22T11:59:30Z', 'just now'],
  ['2026-12-22T11:55:00Z', '5m ago'],
  ['2026-12-20T12:00:00Z', '2d ago'],
  ['2026-11-20T12:00:00Z', 'last month'],
  ['2026-12-22T15:00:00Z', 'in 3h'],
])('%s is %s', (value, text) => {
  expect(formatRelative(value, NOW)).toBe(text)
})

test('shows times in the time zone of the project', () => {
  expect(formatDateTime('2026-12-22T23:30:00Z', 'Europe/Berlin')).toBe('2026-12-23 00:30:00')
})

test('counts', () => {
  expect(plural(1, 'event')).toBe('1 event')
  expect(plural(1200, 'person', 'people')).toBe('1,200 people')
})
