import { expect, test } from 'vitest'

import { intervalFor, SMOOTHING, whyNot, withDates, withPossibleInterval } from './interval'
import { defaultQuery, type InsightQuery } from './query'

const from = (date_from: string, date_to: string | null = null) => intervalFor({ date_from, date_to })

test('the interval follows the dates', () => {
  expect(['dStart', '-24h', '-48h'].map((date) => from(date))).toEqual(['hour', 'hour', 'hour'])
  expect(from('-1h')).toBe('minute')
  expect(intervalFor({ date_from: '-1h', date_to: null }, 'LifecycleQuery')).toBe('hour')
  expect(['-7d', '-90d', 'mStart'].map((date) => from(date))).toEqual(['day', 'day', 'day'])
  expect(['-180d', 'yStart', 'all'].map((date) => from(date))).toEqual(['month', 'month', 'month'])
  expect(from('-1mStart', '-1mEnd')).toBe('day')
})

test('also for dates of one\'s own', () => {
  expect(from('2026-12-01', '2026-12-02')).toBe('hour')
  expect(from('2026-12-01T08:00:00', '2026-12-01T12:00:00')).toBe('minute')
  expect(from('2026-10-01', '2026-12-20')).toBe('day')
  expect(from('2026-01-01', '2026-12-20')).toBe('month')
  expect(from('-6h')).toBe('minute')
  expect(from('-36h')).toBe('hour')
  expect(from('-5w')).toBe('day')
})

test('a chosen interval stays', () => {
  const query = defaultQuery('TrendsQuery')
  expect(withDates(query, { date_from: '-24h', date_to: null }, false)).toMatchObject({ interval: 'hour', dateRange: { date_from: '-24h' } })
  expect(withDates(query, { date_from: '-24h', date_to: null }, true).interval).toBe('day')
  // Smoothing over 7 days does not fit hours.
  const smooth: InsightQuery = { ...query, trendsFilter: { smoothingIntervals: 7 } }
  expect(withDates(smooth, { date_from: '-24h' }, false).trendsFilter).toEqual({})
  expect(withDates(smooth, { date_from: '-14d' }, false).trendsFilter).toEqual({ smoothingIntervals: 7 })
  // A total has no interval.
  const total: InsightQuery = { ...query, trendsFilter: { display: 'BoldNumber' } }
  expect(withDates(total, { date_from: 'all' }, false).interval).toBe('day')
})

test('weekly and monthly active persons need longer periods', () => {
  const active = (math: string, interval: InsightQuery['interval']): InsightQuery => ({
    kind: 'TrendsQuery',
    interval,
    series: [{ kind: 'EventsNode', event: '$pageview', math }],
  })
  expect(whyNot(active('weekly_active', 'day'), 'hour')).toContain('Weekly')
  expect(whyNot(active('weekly_active', 'day'), 'month')).toContain('Weekly')
  expect(whyNot(active('monthly_active', 'day'), 'month')).toBeUndefined()
  expect(withPossibleInterval(active('monthly_active', 'hour')).interval).toBe('day')
  expect(withPossibleInterval(active('dau', 'hour')).interval).toBe('hour')
})

test('averages for minutes, hours and days', () => {
  expect(Object.keys(SMOOTHING)).toEqual(['minute', 'hour', 'day'])
})
