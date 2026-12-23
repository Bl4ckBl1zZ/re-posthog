import { expect, test } from 'vitest'

import type { FunnelStep, TrendResult } from '@/charts'

import { type BreakdownColor, findColor, fixedSlots, propertyKey, withFixedColors, withoutOwnColors } from './breakdown-colors'
import { presetOf, slotOf } from './looks'
import { defaultQuery } from './query'

const browser = { breakdown: '$browser', breakdown_type: 'event' } as const
const color = (breakdownValue: string, colorToken: string | null, more: Partial<BreakdownColor> = {}): BreakdownColor => ({ breakdownValue, breakdownType: 'event', colorToken, ...more })
const row = (breakdown_value: string, order = 0): TrendResult => ({ label: breakdown_value, breakdown_value, order, data: [1], days: ['2026-12-01'], count: 1 })

test('keys are written as PostHog writes them', () => {
  expect(propertyKey(browser)).toBe('event::$browser')
  expect(propertyKey({ breakdown: 'plan', breakdown_type: 'group', breakdown_group_type_index: 0 })).toBe('group:0:plan')
  expect(propertyKey({ breakdown: [1, 2], breakdown_type: 'cohort' })).toBe('cohort')
  expect(propertyKey({ breakdowns: [{ type: 'event', property: 'a' }, { type: 'person', property: 'b' }] })).toBe('event::a\u001fperson::b')
  expect(propertyKey(undefined)).toBeNull()
})

test('the colour of a property counts more than one for every property', () => {
  const colors = [color('Chrome', 'preset-1'), color('Chrome', 'preset-2', { breakdownProperty: 'event::$browser' }), color('Chrome', 'preset-3', { breakdownProperty: 'event::other' })]
  expect(findColor(colors, 'Chrome', browser)?.colorToken).toBe('preset-2')
  expect(findColor(colors, ['Chrome'], { breakdown: 'third', breakdown_type: 'event' })?.colorToken).toBe('preset-1')
  expect(findColor(colors, 'Chrome', { breakdown: 'third', breakdown_type: 'person' })).toBeUndefined()
  expect(findColor(colors, null, browser)).toBeUndefined()
})

test('colours of PostHog stay the same colours, and each can be stored', () => {
  // Blue, green and red, in the order of its theme.
  expect([1, 7, 5].map((number) => slotOf(`preset-${number}`))).toEqual([0, 5, 7])
  for (let slot = 0; slot < 8; slot++) expect(slotOf(presetOf(slot))).toBe(slot)
  expect(slotOf('preset-3', true)).toBe(2)
  expect(slotOf('red')).toBeUndefined()
})

test('a fixed colour beats that of the insight, and no other value gets the same one', () => {
  const results = [row('Chrome'), row('Safari'), row('Firefox')]
  expect(fixedSlots(results, browser, [], false)).toBeUndefined()
  // Chrome gets the colour that is first by itself.
  expect(fixedSlots(results, browser, [color('Safari', 'preset-1')], true)).toEqual([1, 0, 2])
  expect(fixedSlots(results, browser, [color('Safari', 'preset-1')], true, [4, 5, undefined])).toEqual([4, 0, 1])
  // Without a colour the entry changes nothing.
  expect(fixedSlots(results, browser, [color('Safari', null)], true)).toBeUndefined()
})

test('funnels get them on all steps of a value', () => {
  const step = (breakdown_value: string, order: number): FunnelStep => ({ name: 's', order, count: 1, average_conversion_time: null, median_conversion_time: null, breakdown_value })
  const query = { ...defaultQuery('FunnelsQuery'), breakdownFilter: browser }
  const results = [[step('Chrome', 0), step('Chrome', 1)], [step('Safari', 0), step('Safari', 1)]]
  const painted = withFixedColors(query, results, [color('Safari', 'preset-6')], true) as FunnelStep[][]
  expect(painted.map((steps) => steps.map(({ look }) => look?.slot))).toEqual([[0, 0], [5, 5]])
  expect(withFixedColors(query, results, null, true)).toBe(results)
  // The insight has chosen colours for both. That of the dashboard counts more, the other one stays.
  const own = results.map((steps, index) => steps.map((one) => ({ ...one, look: { slot: 3 + index } })))
  const both = withFixedColors(query, own, [color('Safari', 'preset-6')], true) as FunnelStep[][]
  expect(both.map(([first]) => first?.look?.slot)).toEqual([3, 5])
})

test('a colour of one\'s own goes only where the dashboard has fixed one', () => {
  const own = ['Chrome', 'Safari'].map((value) => ({ ...row(value), look: { slot: 1, color: '#123456' } }))
  expect(withoutOwnColors(own, browser, [color('Safari', 'preset-1')]).map(({ look }) => look)).toEqual([{ slot: 1, color: '#123456' }, { slot: 1 }])
  expect(withoutOwnColors(own, browser, null)[1]?.look.color).toBe('#123456')
})
