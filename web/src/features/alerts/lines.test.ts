import { expect, test } from 'vitest'

import { linesOf } from './lines'

test('only limits of the value itself are lines', () => {
  const absolute = { type: 'absolute_value' } as const
  const limits = (type: 'absolute' | 'percentage', lower: number | null, upper: number | null) => ({ configuration: { type, bounds: { lower, upper } } })
  expect(linesOf([{ name: 'Orders', condition: absolute, threshold: limits('absolute', 0, 10) }])).toEqual([
    { label: 'Orders: upper limit', value: 10 },
    { label: 'Orders: lower limit', value: 0 },
  ])
  expect(
    linesOf([
      { name: 'Growth', condition: { type: 'relative_increase' }, threshold: limits('absolute', null, 5) },
      { name: 'Share', condition: absolute, threshold: limits('percentage', null, 5) },
      { name: 'Unusual', condition: absolute, threshold: null },
    ]),
  ).toEqual([])
})
