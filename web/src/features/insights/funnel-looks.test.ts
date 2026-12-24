import { expect, test } from 'vitest'

import { readFunnel } from '@/charts/funnel'

import { chosenInFunnel, customizeFunnel, hiddenInFunnel, withFunnelColors, withHiddenValues, withStepColors } from './funnel-looks'

const step = (order: number, breakdown_value: string | string[]) => ({ name: `Step ${order}`, order, count: 5, average_conversion_time: null, median_conversion_time: null, breakdown_value })
const steps = [
  [step(0, 'Chrome'), step(1, 'Chrome')],
  [step(0, ['Safari']), step(1, ['Safari'])],
]
const filter = {
  resultCustomizations: {
    '{"breakdown_value":"Safari"}': { assignmentBy: 'value', color: 'preset-3' },
    '{"breakdown_value":"Chrome"}': { assignmentBy: 'value', hidden: true },
  },
}

test('finds the colours of a funnel under the names that PostHog gives them', () => {
  const colored = withStepColors(filter, steps) as typeof steps
  expect(colored[0]).toEqual(steps[0])
  expect(colored[1]![0]).toMatchObject({ look: { slot: expect.any(Number) as number } })
  const line = { breakdown_value: ['Safari'], order: 1, days: [], data: [] }
  expect(withFunnelColors(filter, [line])[0]).toMatchObject({ look: { slot: expect.any(Number) as number } })
})

test('draws a colour of one\'s own', () => {
  const own = { resultCustomizations: { '{"breakdown_value":"Safari"}': { assignmentBy: 'value', customColor: '#123456' } } }
  const colored = withStepColors(own, steps)
  expect(readFunnel(colored).groups.map(({ color }) => color)).toEqual([undefined, '#123456'])
})

test('hides the values that were hidden', () => {
  expect(hiddenInFunnel(filter, steps)).toEqual(['[0,"Chrome"]'])
  expect(hiddenInFunnel({ hiddenLegendBreakdowns: ['Safari'] }, steps)).toEqual(['[0,"Safari"]'])
  // One value has no legend to show it again.
  expect(hiddenInFunnel(filter, steps.slice(0, 1))).toEqual([])
  expect(hiddenInFunnel({}, steps)).toEqual([])
})

test('a colour is chosen and taken back under the same name', () => {
  const value = { breakdown_value: 'Chrome' }
  const red = customizeFunnel({ funnelVizType: 'steps' }, value, { color: 'preset-5' })
  expect(chosenInFunnel(red, value)).toMatchObject({ color: 'preset-5' })
  expect(customizeFunnel(red, value, { color: undefined })).toEqual({ funnelVizType: 'steps' })
})

test('hidden values are written in the list of PostHog, and the older form of them goes', () => {
  const values = steps.map(([first]) => first!)
  const next = withHiddenValues(filter, values, new Set(['[0,"Safari"]']))
  expect(next.hiddenLegendBreakdowns).toEqual(['Safari'])
  expect(hiddenInFunnel(next, steps)).toEqual(['[0,"Safari"]'])
  expect(withHiddenValues(next, values, new Set())).not.toHaveProperty('hiddenLegendBreakdowns')
})
