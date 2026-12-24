import { expect, test } from 'vitest'

import { zoomedDates } from './zoom'

test('days are taken as they are, whichever way somebody drags', () => {
  const days = { date_from: '2026-12-18', date_to: '2026-12-20', explicitDate: null }
  expect(zoomedDates('2026-12-18', '2026-12-20', 'day')).toEqual(days)
  expect(zoomedDates('2026-12-20', '2026-12-18', 'day')).toEqual(days)
})

test('hours and minutes end with the last second of the last one', () => {
  expect(zoomedDates('2026-12-18 09:00:00', '2026-12-18 11:00:00', 'hour')).toEqual({ date_from: '2026-12-18 09:00:00', date_to: '2026-12-18 11:59:59', explicitDate: true })
  expect(zoomedDates('2026-12-18T09:00:00', '2026-12-18T09:05:00', 'minute')?.date_to).toBe('2026-12-18 09:05:59')
})

test('weeks and months end with their last day', () => {
  expect(zoomedDates('2026-12-07', '2026-12-14', 'week')?.date_to).toBe('2026-12-20')
  expect(zoomedDates('2026-01-01', '2026-02-01', 'month')?.date_to).toBe('2026-02-28')
})

test('what is no date changes nothing', () => {
  expect(zoomedDates('Start', 'End', 'day')).toBeNull()
})
