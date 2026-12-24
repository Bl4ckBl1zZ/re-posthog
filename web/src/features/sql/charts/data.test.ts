import { expect, test } from 'vitest'

import type { Rows } from '../chart-data'
import { drawnAs } from '../sql-chart'
import { boxesOf, fitOf, heatColor, heatOf, metricOf, pointColumns, pointsOf, stopsOf, writeChange } from './data'

const heat: Rows = {
  columns: ['country', 'browser', 'n'],
  types: ['String', 'Nullable(String)', 'UInt64'],
  rows: [['DE', 'Chrome', 40], ['FR', 'Chrome', 25], ['DE', 'Firefox', 12], ['FR', null, null], ['DE', 'Chrome', 41]],
}

test('two texts and a number are a heat map, also without a choice', () => {
  expect(drawnAs('Auto', heat)).toBe('TwoDimensionalHeatmap')
  const map = heatOf(heat, {})
  if (typeof map === 'string') throw new Error(map)
  expect([map.x, map.y]).toEqual([['DE', 'FR'], ['Chrome', 'Firefox', 'null']])
  expect(map.cells).toEqual([[41, 25], [12, undefined], [undefined, null]])
  expect([map.least, map.most, map.notes.length]).toEqual([12, 41, 1])
})

test('rows of a heat map are sorted by a heading, without a value last', () => {
  const rows = (map: ReturnType<typeof heatOf>) => (typeof map === 'string' ? map : map.y)
  expect(rows(heatOf(heat, { sortColumn: 'DE', sortOrder: 'asc' }))).toEqual(['Firefox', 'Chrome', 'null'])
  expect(rows(heatOf(heat, { sortColumn: 'DE', sortOrder: 'asc' }, null))).toEqual(['Chrome', 'Firefox', 'null'])
  expect(rows(heatOf(heat, {}, { column: '__heatmap_row_label__', order: 'desc' }))).toEqual(['null', 'Firefox', 'Chrome'])
  expect(heatOf({ ...heat, types: ['String', 'UInt64', 'UInt64'] }, {})).toBe('Select columns to build a 2d heatmap')
})

test('colours between two stops', () => {
  const gradient = [{ value: 0, color: '#000000' }, { value: 10, color: '#ffffff' }]
  expect(heatColor(5, stopsOf({ gradient }, 0, 100)).background).toBe('rgb(128, 128, 128)')
  expect(heatColor(50, stopsOf({ gradient, gradientScaleMode: 'relative' }, 0, 100)).background).toBe('rgb(128, 128, 128)')
  expect(heatColor(500, stopsOf({ gradient }, 0, 100))).toEqual({ background: 'rgb(255, 255, 255)', color: '#000' })
  expect(heatColor(3, stopsOf({}, 3, 3)).background).toMatch(/^rgb/)
})

test('points have a number on both axes', () => {
  const data: Rows = { columns: ['name', 'a', 'b'], types: ['String', 'Int64', 'Float64'], rows: [['x', 1, 2], ['y', 2, null], ['z', 3, 6]] }
  const columns = pointColumns(data, { x: 'name', y: ['a', 'b'], breakdown: null })
  expect(columns).toEqual({ x: 'a', y: ['b'], breakdown: null })
  const sets = pointsOf(data, columns)
  expect(sets).toEqual([{ name: 'b', order: 0, points: [{ x: 1, y: 2 }, { x: 3, y: 6 }] }])
  expect(fitOf(sets[0]!.points)).toEqual({ slope: 2, start: 0 })
  expect(fitOf([{ x: 1, y: 1 }, { x: 1, y: 2 }])).toBeNull()
})

test('boxes need their numbers in order', () => {
  const columns = ['day', 'min', 'q1', 'p50', 'avg', 'q3', 'max']
  const types = ['String', ...Array.from({ length: 6 }, () => 'Float64')]
  const rows = [['Mon', 1, 4, 6, 7, 9, 40], ['Tue', 5, 4, 6, 7, 9, 40], ['Wed', null, 4, 6, 7, 9, 40]]
  const made = boxesOf({ columns, types, rows }, {})
  if (typeof made === 'string') throw new Error(made)
  expect(made.boxes).toHaveLength(1)
  // One and a half times the height of the box, and no further.
  expect(made.boxes[0]).toMatchObject({ x: 'Mon', low: 1, high: 16.5 })
  expect(made.notes).toHaveLength(1)
  expect(boxesOf({ columns, types, rows }, { xAxisColumn: null })).toMatch(/Select an X-axis column/)
  expect(boxesOf({ columns, types, rows: [rows[0]!, rows[0]!] }, {})).toMatch(/several rows/)
  expect(boxesOf({ columns: ['day'], types: ['String'], rows: [['Mon']] }, {})).toBe('Select a column for min.')
})

test('a number with its change', () => {
  const data = (...values: (number | null)[]): Rows => ({ columns: ['n'], types: ['Float64'], rows: values.map((value) => [value]) })
  expect(metricOf(data(10, null, 15), 'n', {})).toEqual({ points: [10, null, 15], value: 15, change: 0.5 })
  expect(metricOf(data(10, 20), 'n', { summary: 'average' }).value).toBe(15)
  expect(metricOf(data(10, 20), 'n', { summary: 'total' }).value).toBe(30)
  expect(metricOf(data(7), 'n', {}).change).toBeNull()
  expect([0.5, -0.123, 0, Infinity, 150].map(writeChange)).toEqual(['+50%', '-12.3%', '0%', '∞', '∞'])
})
