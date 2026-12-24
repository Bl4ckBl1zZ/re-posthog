import { expect, test } from 'vitest'

import type { Span } from './api'
import { flameOf, layFlame, typicalOf } from './flame'

let made = 0
const span = (name: string, parent: string, duration_nano: number, at = 0): Span => ({
  uuid: `u${++made}`,
  trace_id: 'T',
  span_id: `${name}${made}`,
  parent_span_id: parent,
  name,
  kind: 1,
  service_name: 'shop',
  status_code: 0,
  status_message: '',
  timestamp: new Date(Date.UTC(2026, 0, 1) + at).toISOString(),
  end_time: '',
  duration_nano,
  is_root_span: parent === '',
  attributes: {},
  resource_attributes: {},
  trace_duration: 0,
})
const trace = (order: number, read: number) => {
  const root = span('request', '', 1000)
  const wanted = span('order', root.span_id, order)
  return [root, wanted, span('read', wanted.span_id, read), span('read', wanted.span_id, read, 1), span('other', root.span_id, 100, 2)]
}

test('calls of several traces are averages of one operation, without what is around it', () => {
  const flame = flameOf([trace(400, 100), trace(600, 200)], 'shop', 'order')
  expect(flame.samples).toBe(2)
  expect(flame.calls.map(({ name, count, total, depth }) => [name, count, total, depth])).toEqual([
    ['order', 2, 1000, 0],
    ['read', 4, 600, 1],
  ])
  const [order, read] = layFlame(flame, null, 1000)
  expect(order).toMatchObject({ row: 0, left: 0, width: 0.5, average: 500 })
  expect(read).toMatchObject({ row: 1, left: 0, average: 300 })
  expect(read?.width).toBeCloseTo(0.3)
  // Zoomed in, a call takes all of the width.
  expect(layFlame(flame, read!.call.key, 300)).toMatchObject([{ row: 0, left: 0, width: 1 }])
  expect(layFlame(flame, 'unknown', 300)).toEqual([])
})

test('calls at the same time stay inside of the one that made them', () => {
  const boxes = layFlame(flameOf([trace(100, 100)], 'shop', 'order'), null, 100)
  expect(boxes[1]).toMatchObject({ left: 0, width: 1 })
})

test('traces with a usual duration are taken, each once', () => {
  const spans = [1, 50, 52, 54, 900].map((duration_nano, index) => ({ trace_id: `t${index}`, duration_nano }))
  expect(typicalOf([...spans, { trace_id: 't2', duration_nano: 53 }], 2).map(({ trace_id }) => trace_id)).toEqual(['t2', 't1'])
  expect(typicalOf([], 3)).toEqual([])
})
