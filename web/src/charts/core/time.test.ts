import { describe, expect, test } from 'vitest'
import type { Interval } from '../types'
import {
  bucketEnd,
  bucketOf,
  bucketStart,
  bucketTitle,
  incompleteFrom,
  parseBuckets,
  timeTicks,
  toInstant,
  wallClock,
} from './time'

const NY = 'America/New_York'
const BERLIN = 'Europe/Berlin'
const HOUR = 3600_000
const iso = (instant: number) => new Date(instant).toISOString()
const wall = (year: number, month: number, day: number, hour = 0, minute = 0) => ({ year, month, day, hour, minute, second: 0 })
const range = (start: string, count: number, step: number) =>
  Array.from({ length: count }, (_, i) => iso(Date.parse(start) + i * step))
const list = (count: number, start: string) => range(start, count, 24 * HOUR).map((day) => day.slice(0, 10))
const labels = (days: string[], interval: Interval, pixels: number, zone = 'UTC', weekStart: 0 | 1 = 0) => {
  const buckets = parseBuckets(days, zone)
  const x = (index: number) => (index / Math.max(1, days.length - 1)) * pixels
  return timeTicks(buckets, interval, x, (text) => text.length * 6, weekStart).map(({ label }) => label)
}

describe('daylight saving', () => {
  test('ordinary, repeated and skipped times', () => {
    expect(iso(toInstant(wall(2026, 7, 1, 12), NY))).toBe('2026-07-01T16:00:00.000Z')
    expect(iso(toInstant(wall(2026, 11, 1, 1), NY))).toBe('2026-11-01T05:00:00.000Z')
    expect(iso(toInstant(wall(2026, 11, 1, 1), NY, true))).toBe('2026-11-01T06:00:00.000Z')
    // 02:30 does not exist; the clock shows 03:30.
    expect(wallClock(toInstant(wall(2026, 3, 8, 2, 30), NY), NY)).toMatchObject({ hour: 3, minute: 30 })
  })

  test('a day lasts 23, 24 or 25 hours', () => {
    const length = (day: string, zone: string) => {
      const bucket = parseBuckets([day], zone)[0]!
      return (bucketEnd(bucket, 'day', zone) - bucketStart(bucket, zone)) / HOUR
    }
    expect(length('2026-03-08', NY)).toBe(23)
    expect(length('2026-11-01', NY)).toBe(25)
    expect(length('2026-10-25', BERLIN)).toBe(25)
    expect(length('2026-10-25', 'UTC')).toBe(24)
    expect(length('2026-10-04', 'Australia/Lord_Howe')).toBe(23.5)
    // Midnight does not exist on this day.
    expect(length('2026-09-06', 'America/Santiago')).toBe(23)
  })

  test('the repeated hour is one hour later, in both notations', () => {
    const plain = parseBuckets(['2026-11-01 00:00:00', '2026-11-01 01:00:00', '2026-11-01 01:00:00', '2026-11-01 02:00:00'], NY)
    const instants = parseBuckets(range('2026-11-01T04:00:00Z', 4, HOUR), NY)
    for (const buckets of [plain, instants]) {
      expect(buckets.map((bucket) => iso(bucketStart(bucket, NY)))).toEqual(range('2026-11-01T04:00:00Z', 4, HOUR))
    }
    expect(bucketTitle(plain[1]!, 'hour', NY)).toBe('Sun, Nov 1, 2026, 1:00 AM EDT')
    expect(bucketTitle(plain[2]!, 'hour', NY)).toBe('Sun, Nov 1, 2026, 1:00 AM EST')
    expect(bucketTitle(plain[3]!, 'hour', NY)).toBe('Sun, Nov 1, 2026, 2:00 AM')
  })

  test('half hours of a repeated hour', () => {
    const buckets = parseBuckets(range('2026-11-01T05:00:00Z', 5, HOUR / 2), NY)
    expect(buckets.map(({ repeated }) => repeated)).toEqual([false, false, true, true, false])
  })
})

test('an instant is read in the project time zone, not the browser one', () => {
  expect(bucketTitle(parseBuckets(['2026-12-01T00:00:00+01:00'], BERLIN)[0]!, 'day', BERLIN)).toBe('Tue, Dec 1, 2026')
  expect(bucketTitle(parseBuckets(['2026-12-01T00:00:00+01:00'], NY)[0]!, 'day', NY)).toBe('Mon, Nov 30, 2026')
})

test('an unknown time zone falls back to UTC', () => {
  expect(iso(toInstant(wall(2026, 1, 1), 'Mars/Base'))).toBe('2026-01-01T00:00:00.000Z')
})

test('week start decides which days belong to a week', () => {
  const [bucket] = parseBuckets(['2026-12-23'], 'UTC')
  expect(bucketTitle(bucket!, 'week', 'UTC', 0)).toBe('Dec 20, 2026 – Dec 26, 2026')
  expect(bucketTitle(bucket!, 'week', 'UTC', 1)).toBe('Dec 21, 2026 – Dec 27, 2026')
  expect(labels(list(28, '2026-12-01'), 'day', 300, 'UTC', 0)).toEqual(['Dec 6', 'Dec 13', 'Dec 20', 'Dec 27'])
  expect(labels(list(28, '2026-12-01'), 'day', 300, 'UTC', 1)).toEqual(['Dec 7', 'Dec 14', 'Dec 21', 'Dec 28'])
})

describe('incomplete periods', () => {
  test('today is in progress until midnight in the project time zone', () => {
    const buckets = parseBuckets(['2026-12-21', '2026-12-22'], NY)
    expect(incompleteFrom(buckets, 'day', NY, Date.parse('2026-12-23T04:59:59Z'))).toBe(1)
    expect(incompleteFrom(buckets, 'day', NY, Date.parse('2026-12-23T05:00:00Z'))).toBe(2)
  })
  test('weeks, months, quarters and years', () => {
    const at = Date.parse('2026-12-22T11:00:00Z')
    expect(incompleteFrom(parseBuckets(['2026-12-13', '2026-12-20'], 'UTC'), 'week', 'UTC', at)).toBe(1)
    expect(incompleteFrom(parseBuckets(['2026-11-01', '2026-12-01'], 'UTC'), 'month', 'UTC', at)).toBe(1)
    expect(incompleteFrom(parseBuckets(['2026-07-01', '2026-10-01'], 'UTC'), 'quarter', 'UTC', at)).toBe(1)
    expect(incompleteFrom(parseBuckets(['2025-01-01', '2026-01-01'], 'UTC'), 'year', 'UTC', at)).toBe(1)
    expect(incompleteFrom([], 'day', 'UTC', at)).toBe(0)
  })
})

test('annotations land in their period', () => {
  const days = parseBuckets(['2026-12-01', '2026-12-02', '2026-12-03'], NY)
  expect(bucketOf('2026-12-02', days, 'day', NY)).toBe(1)
  // Already the 3rd in UTC, still the 2nd in New York.
  expect(bucketOf('2026-12-03T03:00:00Z', days, 'day', NY)).toBe(1)
  expect(bucketOf('2026-11-30', days, 'day', NY)).toBe(-1)
  expect(bucketOf('2026-12-04', days, 'day', NY)).toBe(-1)
  expect(bucketOf('2026-12-02', [], 'day', NY)).toBe(-1)
})

describe('ticks', () => {
  test('follow the room there is', () => {
    expect(labels(list(5, '2026-12-01'), 'day', 600)).toEqual(['Dec 1', 'Dec 2', 'Dec 3', 'Dec 4', 'Dec 5'])
    expect(labels(list(365, '2026-01-01'), 'day', 800)).toEqual([
      'Jan 2026', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec',
    ])
  })
  test('hours name the day at midnight, also on a day with 25 hours', () => {
    const texts = labels(range('2026-11-01T04:00:00Z', 26, HOUR), 'hour', 500, NY)
    expect(texts[0]).toBe('Nov 1')
    expect(texts.at(-1)).toBe('Nov 2')
    expect(texts).toContain('12:00 PM')
  })
  test('one period, and too little room', () => {
    expect(labels(['2026-12-01'], 'day', 600)).toEqual(['Dec 1'])
    expect(labels([], 'day', 600)).toEqual([])
    expect(labels(list(9, '2026-12-08'), 'day', 20)).toHaveLength(1)
  })
})
