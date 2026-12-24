import { expect, test } from 'vitest'

import { changedPlaces, closeGaps, compactionOf, heightOf, inOrder, nudge, type Placed, placeTiles, spacingOf } from './layout'

const tile = (id: number, sm?: object, text: { body: string } | null = null) => ({ id, layouts: (sm ? { sm } : {}) as never, text })
const overlaps = (all: Placed[]) =>
  all.some((a) => all.some((b) => a.id !== b.id && a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h))

test('tiles without a place go below the others, two in a row', () => {
  const placed = placeTiles([tile(1, { x: 0, y: 0, w: 12, h: 2 }), tile(2), tile(3), tile(4), tile(5, undefined, { body: '' })])
  expect(placed.map(({ id, x, y }) => [id, x, y])).toEqual([[1, 0, 0], [2, 0, 2], [3, 6, 2], [4, 0, 7], [5, 0, 12]])
})

test('a wrong stored place still fits into the grid', () => {
  const [placed] = placeTiles([tile(1, { x: 40, y: -3, w: 99, h: 'x' })])
  expect(placed).toEqual({ id: 1, x: 0, y: 0, w: 12, h: 5 })
})

test('moves and sizes without dragging', () => {
  const all = placeTiles([tile(1), tile(2), tile(3)])
  expect(inOrder(nudge(all, 2, 'earlier')).map(({ id }) => id)).toEqual([2, 1, 3])
  expect(inOrder(nudge(all, 2, 'later')).map(({ id }) => id)).toEqual([1, 3, 2])
  expect(nudge(all, 1, 'earlier')).toEqual(all)
  const wide = nudge(all, 1, { w: 8 })
  expect(wide.find(({ id }) => id === 1)?.w).toBe(8)
  for (const result of [wide, nudge(all, 2, 'later'), nudge(all, 3, 'earlier'), nudge(all, 1, { h: 9 })]) {
    expect(overlaps(result)).toBe(false)
    expect(result).toHaveLength(3)
  }
})

test('rows have gaps between them', () => {
  expect(heightOf(2)).toBe(176)
})

test('gaps close upwards, and only what moved is saved', () => {
  const all = placeTiles([tile(1, { x: 0, y: 0, w: 6, h: 2 }), tile(2, { x: 0, y: 5, w: 6, h: 2 }), tile(3, { x: 6, y: 1, w: 6, h: 2 })])
  const closed = closeGaps(all)
  expect(closed.map(({ id, y }) => [id, y])).toEqual([[1, 0], [3, 0], [2, 2]])
  expect(changedPlaces(all, closed).map(({ id }) => id)).toEqual([3, 2])
  expect(changedPlaces(closed, closeGaps(closed))).toEqual([])
})

test('settings that nobody knows count as the usual ones', () => {
  expect(spacingOf({ tile_spacing: 'constructor' })).toBe('standard')
  expect(spacingOf({ tile_spacing: 'tight' })).toBe('tight')
  expect(compactionOf(undefined)).toBe('vertical')
  expect(compactionOf({ layout_compaction: 'stable' })).toBe('stable')
  expect(heightOf(2, 8)).toBe(168)
})
