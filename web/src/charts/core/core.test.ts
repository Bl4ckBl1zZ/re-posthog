import { describe, expect, test } from 'vitest'
import { BREAKDOWN_NULL, BREAKDOWN_OTHER } from '../types'
import { cell, toCsv } from './csv'
import { breakdownLabel, formatDuration, formatShare, formatValue } from './format'
import { heat, quantileBounds } from './heat'
import { truncate } from './measure'
import { linearScale, linearTicks, logScale } from './scale'

describe('formats', () => {
  test.each([
    [0, '0'],
    [1234567, '1,234,567'],
    [-1234.567, '-1,234.57'],
    [0.000012, '0.000012'],
    [1.7e15, '1.7E15'],
    [-1e300, '-1E300'],
    [null, '–'],
    [undefined, '–'],
    [NaN, '–'],
    [Infinity, '–'],
  ])('number %s', (value, text) => expect(formatValue(value)).toBe(text))

  test('compact, decimals, prefix and postfix', () => {
    expect(formatValue(12900, { kind: 'numeric' }, { compact: true })).toBe('12.9K')
    expect(formatValue(12900, { kind: 'short' })).toBe('12.9K')
    expect(formatValue(3, { kind: 'numeric', decimals: 2, prefix: '~', postfix: ' req' })).toBe('~3.00 req')
  })

  test('percent', () => {
    expect(formatValue(12.345, { kind: 'percentage' })).toBe('12.35%')
    expect(formatValue(0.5, { kind: 'percentage_scaled' })).toBe('50%')
    expect(formatShare(0.4567)).toBe('45.7%')
    expect(formatShare(NaN)).toBe('–')
  })

  test('currency', () => {
    expect(formatValue(1234.5, { kind: 'currency' })).toBe('$1,234.50')
    expect(formatValue(1234, { kind: 'currency', currency: 'JPY' })).toBe('¥1,234')
    expect(formatValue(1234.5, { kind: 'currency', currency: 'EUR' }, { locale: 'de-DE' })).toBe('1.234,50\u00a0€')
    expect(formatValue(5, { kind: 'currency', currency: 'credits' })).toBe('5 credits')
  })

  test.each([
    [0, '0s'],
    [0.0123, '12.3ms'],
    [4.26, '4.3s'],
    [45, '45s'],
    [59.7, '1m'],
    [132, '2m 12s'],
    [3599.9, '1h'],
    [3840, '1h 4m'],
    [86399, '1d'],
    [90000, '1d 1h'],
    [-132, '-2m 12s'],
  ])('duration %s', (seconds, text) => expect(formatDuration(seconds)).toBe(text))

  test('milliseconds', () => expect(formatValue(1500, { kind: 'duration_ms' })).toBe('1.5s'))

  test('breakdown values', () => {
    expect(breakdownLabel(BREAKDOWN_OTHER)).toBe('Other')
    expect(breakdownLabel(BREAKDOWN_NULL)).toBe('None')
    expect(breakdownLabel('')).toBe('(empty)')
    expect(breakdownLabel(['Chrome', null, 3])).toBe('Chrome · None · 3')
  })
})

describe('scales', () => {
  test('ticks are round and cover the range', () => {
    expect(linearTicks(0, 97, 5)).toEqual([0, 20, 40, 60, 80, 100])
    expect(linearTicks(-12, 9, 4)).toEqual([-20, -10, 0, 10])
    expect(linearTicks(0, 0.3, 3)).toEqual([0, 0.1, 0.2, 0.3])
  })
  test('all zero still has a range', () => {
    const { at, ticks } = linearScale(0, 0, 100, 0, 4)
    expect(ticks.length).toBeGreaterThan(1)
    expect(at(0)).toBe(100)
  })
  test.each([1e-300, 1e-6, 1, 1e15, 1e300])('range up to %s stays finite', (max) => {
    const { at, ticks } = linearScale(0, max, 100, 0, 5)
    expect(ticks.length).toBeLessThan(12)
    expect(at(max)).toBeGreaterThanOrEqual(0)
    expect(at(max)).toBeLessThan(50)
  })
  test('durations step by minutes and hours', () => {
    expect(linearTicks(0, 3000, 4, { kind: 'duration' })).toEqual([0, 900, 1800, 2700, 3600])
    expect(linearTicks(0, 240_000, 4, { kind: 'duration_ms' })).toEqual([0, 60_000, 120_000, 180_000, 240_000])
  })
  test('log', () => {
    const { at, ticks } = logScale(3, 9000, 100, 0, 4)
    expect(ticks).toEqual([1, 10, 100, 1000, 10000])
    expect(at(100)).toBeCloseTo(50)
    expect(at(0)).toBeNaN()
    expect(at(-5)).toBeNaN()
    expect(logScale(Infinity, -Infinity, 100, 0, 4).ticks[0]).toBe(1)
  })
})

test('CSV quotes text and defuses formulas, but not numbers', () => {
  const csv = toCsv({
    columns: ['Name', 'Value'],
    rows: [
      [cell('a "b", c'), cell(-5, '−5')],
      [cell('=HYPERLINK("x")'), cell(null)],
      [cell('two\nlines'), cell(1234.5, '1,234.5')],
    ],
  })
  expect(csv).toBe('Name,Value\r\n"a ""b"", c",-5\r\n"\'=HYPERLINK(""x"")",\r\n"two\nlines",1234.5')
})

test('truncate keeps to the width', () => {
  const measure = (text: string) => text.length
  expect(truncate('short', 10, measure)).toBe('short')
  expect(truncate('a long event name', 8, measure)).toBe('a long…')
  expect(truncate('/docs/getting-started/installation', 13, measure, true)).toBe('/doc…allation')
  expect(truncate('anything', 0, measure)).toBe('')
  expect(truncate('x'.repeat(100_000), 20, measure)).toHaveLength(20)
})

test('heat', () => {
  expect(heat(null, 0, 10)).toBeUndefined()
  expect(heat(0, 0, 10)).toBeUndefined()
  expect(heat(10, 0, 10)?.background).toBe('var(--chart-heat-6)')
  expect(heat(0.1, 0, 10)?.background).toBe('var(--chart-heat-1)')
  expect(heat(-10, -10, 10)?.background).toBe('var(--chart-cold-3)')
  expect(heat(5, 5, 5)?.background).toBe('var(--chart-heat-6)')
  expect(quantileBounds([1, 2, 3, 4, 5, 600])).toEqual([1, 2, 3, 4, 5, 600])
  expect(quantileBounds([7, 7, 7])).toEqual([7])
  expect(quantileBounds([0, -1])).toEqual([])
})
