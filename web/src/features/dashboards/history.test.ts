import { expect, test } from 'vitest'

import { NO_STEPS, redo, undo, withStep } from './history'
import { changedPlaces, closeGaps, type Placed } from './layout'

const box = (id: number, x: number, y: number, w = 6, h = 2): Placed => ({ id, x, y, w, h })
const all = new Set([1, 2])

test('a change is taken back and done again', () => {
  const steps = withStep(NO_STEPS, { before: [box(1, 0, 0)], after: [box(1, 6, 0)] })
  const back = undo(steps, all)
  expect(back?.places).toEqual([box(1, 0, 0)])
  expect(undo(back!.steps, all)).toBeNull()
  const again = redo(back!.steps, all)
  expect(again?.places).toEqual([box(1, 6, 0)])
  expect(redo(again!.steps, all)).toBeNull()
})

test('a new change leaves nothing to do again', () => {
  const steps = withStep(NO_STEPS, { before: [box(1, 0, 0)], after: [box(1, 6, 0)] })
  const back = undo(steps, all)!.steps
  expect(withStep(back, { before: [box(2, 0, 0)], after: [box(2, 0, 4)] }).undone).toEqual([])
})

test('a tile that is gone is not brought back by its place', () => {
  const steps = withStep(withStep(NO_STEPS, { before: [box(2, 0, 0)], after: [box(2, 6, 0)] }), { before: [box(1, 0, 0)], after: [box(1, 6, 0)] })
  expect(undo(steps, new Set([2]))?.places).toEqual([box(2, 0, 0)])
  expect(undo(steps, new Set())).toBeNull()
})

test('only what moved is sent', () => {
  expect(changedPlaces([box(1, 0, 0), box(2, 6, 0)], [box(1, 0, 0), box(2, 6, 1)])).toEqual([box(2, 6, 1)])
})

test('tiles close the gaps above them', () => {
  expect(closeGaps([box(1, 0, 3), box(2, 0, 9), box(3, 6, 1)]).map(({ id, y }) => [id, y])).toEqual([
    [3, 0],
    [1, 0],
    [2, 2],
  ])
})
