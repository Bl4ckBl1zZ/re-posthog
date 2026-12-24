import { expect, test } from 'vitest'

import type { TrendResult } from '@/charts'

import { hideIn, storedHidden } from './hidden'
import { customizationsOf, customize, customizeBy, hiddenOf, withLooks } from './looks'
import { defaultQuery, drawnLike, type InsightQuery, runnable, type TrendsFilter } from './query'

const trends = (trendsFilter: TrendsFilter = {}): InsightQuery => ({ ...defaultQuery('TrendsQuery'), trendsFilter })
const result = (order: number, data: number[], more: Partial<TrendResult> = {}): TrendResult => ({ label: `event ${order}`, order, data, days: [], count: 0, ...more })
const stored = ({ trendsFilter }: InsightQuery) => trendsFilter?.resultCustomizations

const plain = [result(0, [1, 2]), result(1, [10, 20])]
const broken = [result(0, [1], { breakdown_value: 'Chrome' }), result(0, [2], { breakdown_value: ['Safari'] })]

test('choices are stored under the keys of PostHog', () => {
  expect(stored(customize(trends(), plain, 1, { color: 'preset-3' }))).toEqual({ '{"series":1}': { assignmentBy: 'value', color: 'preset-3' } })
  for (const [index, value] of ['Chrome', 'Safari'].entries()) {
    expect(Object.keys(stored(customize(trends(), broken, index, { label: 'x' })) as object)).toEqual([`{"series":0,"breakdown_value":["${value}"]}`])
  }
  const formulas = trends({ formulaNodes: [{ formula: 'A' }, { formula: 'B' }] })
  expect(Object.keys(stored(customize(customize(formulas, plain, 0, { hidden: true }), plain, 1, { hidden: true })) as object)).toEqual([
    '{"series":"formula"}',
    '{"series":"formula2"}',
  ])
  expect(stored(customize(trends({ resultCustomizationBy: 'position' }), broken, 1, { color: 'preset-1' }))).toEqual({
    1: { assignmentBy: 'position', color: 'preset-1' },
  })
})

test('a choice is taken back, and unknown ones stay', () => {
  const others = { '{"series":7}': { assignmentBy: 'value', color: 'preset-9' }, '{"series":0}': { assignmentBy: 'value', customColor: '#fff', label: 'Ours' } }
  const query = trends({ display: 'ActionsBar', resultCustomizations: others })
  expect(stored(customize(query, plain, 0, { label: undefined }))).toEqual({ ...others, '{"series":0}': { assignmentBy: 'value', customColor: '#fff' } })
  const once = customize(trends(), plain, 0, { color: 'preset-2' })
  expect(customize(once, plain, 0, { color: undefined }).trendsFilter).toEqual({})
})

test('both periods share a look, and looks can move from values to places', () => {
  const periods = [result(0, [1], { compare_label: 'current' }), result(1, [1], { compare_label: 'current' }), result(0, [1], { compare_label: 'previous' }), result(1, [1], { compare_label: 'previous' })]
  const query = customize(trends(), periods, 1, { color: 'preset-7', label: 'Orders' })
  expect(withLooks(query, periods).map(({ look }) => look)).toEqual([undefined, { slot: 5, label: 'Orders' }, undefined, { slot: 5, label: 'Orders' }])
  const moved = customizeBy(query, periods, 'position')
  expect(moved.trendsFilter).toEqual({ resultCustomizationBy: 'position', resultCustomizations: { 1: { assignmentBy: 'position', color: 'preset-7' } } })
  expect(customizationsOf(moved, periods)[3]).toEqual({ assignmentBy: 'position', color: 'preset-7' })
})

test('axes are chosen, or found from the size of the values', () => {
  const axes = (query: InsightQuery, results: TrendResult[]) => withLooks(query, results).map(({ look }) => look?.axis)
  const large = [result(0, [900]), result(1, [3]), result(2, [1000]), result(3, [0])]
  expect(axes(trends(), large)).toEqual([undefined, undefined, undefined, undefined])
  expect(axes(trends({ showMultipleYAxes: true }), large)).toEqual([0, 1, 0, 1])
  expect(axes(trends({ showMultipleYAxes: true, display: 'ActionsBar' }), large)[0]).toBeUndefined()
  const chosen = customize(trends({ showMultipleYAxes: true }), large, 2, { yAxisPosition: 'right' })
  expect(axes(chosen, large)).toEqual([0, 0, 1, 0])
  const periods = [result(0, [100], { compare_label: 'current' }), result(1, [1]), result(0, [1], { compare_label: 'previous' })]
  expect(axes(trends({ showMultipleYAxes: true }), periods)).toEqual([0, 1, 0])
})

test('the only result cannot be hidden, and looks are not sent to the server', () => {
  const query = customize(trends({ display: 'ActionsLineGraph', showTrendLines: true, yAxisMin: 3 }), plain, 0, { hidden: true })
  expect(hiddenOf(query, plain)).toEqual(['[0,null]'])
  expect(hiddenOf(query, plain.slice(0, 1))).toEqual([])
  expect(runnable(query)).toEqual(runnable(trends({ display: 'ActionsLineGraph' })))
})

test('any colour is drawn, and text that is none is not', () => {
  const colour = (customColor: string) => withLooks(trends({ resultCustomizations: { '{"series":0}': { color: 'preset-2', customColor } } }), plain)[0]!.look
  expect(colour('#12ab34')).toEqual({ slot: 6, color: '#12ab34' })
  expect(colour('url(#x)')).toEqual({ slot: 6 })
})

test('a stored legend has its place only if it is switched on, and lines are curves unless told otherwise', () => {
  expect(drawnLike({ showLegend: true, legendPosition: 'left', chartStyle: { curve: 'linear' } })).toEqual({ smooth: false, legendPosition: 'left' })
  expect(drawnLike({ legendPosition: 'left', chartStyle: null })).toEqual({ smooth: true })
  expect(drawnLike({ showLegend: true, legendPosition: 'middle' })).toEqual({ smooth: true })
})

test('boxes in the table keep what is hidden in the insight', () => {
  const query = trends({ display: 'ActionsLineGraph' })
  const [first, second] = plain.map((one) => `[${one.order},null]`)
  const hidden = hideIn(query, plain, [second!])
  expect(stored(hidden)).toEqual({ '{"series":1}': { assignmentBy: 'value', hidden: true } })
  expect(storedHidden(hidden, plain)).toEqual([second])
  expect(hideIn(hidden, plain, []).trendsFilter).toEqual({ display: 'ActionsLineGraph' })
  expect(storedHidden(hideIn(hidden, plain, [first!]), plain)).toEqual([first])
  // A single number has nothing to hide.
  expect(storedHidden({ ...hidden, trendsFilter: { ...hidden.trendsFilter, display: 'BoldNumber' } }, plain)).toEqual([])
})

test('stickiness keeps its looks in a filter of its own', () => {
  const query = defaultQuery('StickinessQuery')
  const results = plain.map((one) => ({ ...one, days: [1, 2] })) as unknown as TrendResult[]
  const next = customize(query, results, 0, { color: 'preset-3' })
  expect(next.stickinessFilter).toEqual({ resultCustomizations: { '{"series":0}': { assignmentBy: 'value', color: 'preset-3' } } })
  expect(next).not.toHaveProperty('trendsFilter')
})
