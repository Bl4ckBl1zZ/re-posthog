import { expect, test } from 'vitest'

import { bandsOf, groupOf, moveBand, stack } from './groups'

const box = (id: number, x: number, y: number, w = 6, h = 2) => ({ id, x, y, w, h })
const tiles = [
  { id: 1, group_key: null },
  { id: 2, group_key: 'a' },
  { id: 3, group_key: null },
  { id: 4, group_key: 'a' },
]
// The second tile of the group is below a tile that is in none.
const places = [box(1, 0, 0), box(2, 0, 2), box(3, 0, 4), box(4, 0, 6)]
const ids = (bands: ReturnType<typeof bandsOf>) => bands.map(({ group, places: all }) => [group, all.map(({ id }) => id)])

test('groups stand where their first tile is, and other tiles fill the gaps', () => {
  const bands = bandsOf(places, tiles)
  expect(ids(bands)).toEqual([[null, [1]], ['a', [2, 4]], [null, [3]]])
  expect(bands[1]?.places.map(({ y }) => y)).toEqual([0, 4])
  const all = stack(bands)
  expect(all.map(({ id, y }) => [id, y])).toEqual([[1, 0], [2, 2], [4, 6], [3, 8]])
  // Once saved like this, it stays like this.
  expect(stack(bandsOf(all, tiles))).toEqual(all)
})

test('tabs have the tiles without a group last', () => {
  expect(ids(bandsOf(places, tiles, true))).toEqual([['a', [2, 4]], [null, [1, 3]]])
})

test('without groups nothing changes', () => {
  expect(stack(bandsOf(places, []))).toEqual(places)
  expect(bandsOf([], [])).toEqual([])
})

test('groups that are not known, or stored in another way', () => {
  expect(groupOf(undefined, 'x').title).toBe('Untitled group')
  expect(groupOf({ groups: {} }, 'constructor').title).toBe('Untitled group')
  expect(groupOf({ groups: { a: { title: 5, collapsed: 'yes', color: 3 } as never } }, 'a')).toEqual({ title: 'Untitled group', collapsed: false, color: null })
})

test('groups without tiles are shown where tiles can be put into them', () => {
  expect(ids(bandsOf(places, tiles, false, ['a', 'b']))).toEqual([[null, [1]], ['a', [2, 4]], [null, [3]], ['b', []]])
  expect(stack(bandsOf([], [], false, ['b']))).toEqual([])
})

test('a group goes up and down as a whole', () => {
  const bands = bandsOf(places, tiles)
  const up = moveBand(bands, 'group a', -1)
  expect(ids(up)).toEqual([['a', [2, 4]], [null, [1]], [null, [3]]])
  expect(stack(up).find(({ id }) => id === 1)?.y).toBe(6)
  // There is nothing above the first.
  expect(moveBand(up, 'group a', -1)).toEqual(up)
})
