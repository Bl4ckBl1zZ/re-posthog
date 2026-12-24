import { expect, test } from 'vitest'

import type { InsightQuery } from '@/features/insights/query'

import { withSettings } from './display-options'
import { isResultFilter } from './result-filter'
import { propertiesOf } from './result-menu'
import { rowsOf } from './tile-tools'

const result = (breakdownFilter: object, breakdown: unknown) => ({ title: 'x', source: { source: { kind: 'TrendsQuery', series: [], breakdownFilter }, breakdown } }) as unknown as Parameters<typeof propertiesOf>[0]
const byPlan = { breakdown: 'plan', breakdown_type: 'event' }

test('a value of a breakdown becomes a condition, and what no condition can say does not', () => {
  expect(propertiesOf(result(byPlan, 'pro'))).toEqual([{ type: 'event', key: 'plan', operator: 'exact', value: ['pro'] }])
  expect(propertiesOf(result(byPlan, '$$_posthog_breakdown_null_$$'))).toEqual([{ type: 'event', key: 'plan', operator: 'is_not_set' }])
  // "Other" stands for many values, and a cohort is no property.
  expect(propertiesOf(result(byPlan, '$$_posthog_breakdown_other_$$'))).toEqual([])
  expect(propertiesOf(result({ breakdown: [3], breakdown_type: 'cohort' }, 3))).toEqual([])
  expect(propertiesOf(result({}, undefined))).toEqual([])
})

test('a result filter of an address is checked', () => {
  expect(isResultFilter({ tile: 1, title: 'pro', properties: [{ type: 'event', key: 'plan' }] })).toBe(true)
  expect(isResultFilter({ tile: '1', title: 'pro', properties: [] })).toBe(false)
  expect(isResultFilter({ tile: 1, title: 'pro', properties: ['plan'] })).toBe(false)
})

test('rows of SQL become a table, and other results do not', () => {
  const table = rowsOf({ result: [['free', 812], ['pro', { a: 1 }]], columns: ['plan'] })
  expect(table?.columns).toEqual(['plan', 'Column 2'])
  expect(table?.rows).toHaveLength(2)
  expect(rowsOf({ result: [{ label: '$pageview' }] })).toBeNull()
  expect(rowsOf({ result: [] })).toBeNull()
})

test('a display option is set beside the others, and goes when it is the usual one again', () => {
  const query = { kind: 'TrendsQuery', series: [], trendsFilter: { display: 'ActionsBar' } } as unknown as InsightQuery
  const hidden = withSettings(query, { showLegend: false })
  expect(hidden.trendsFilter).toEqual({ display: 'ActionsBar', showLegend: false })
  expect(withSettings(hidden, { showLegend: undefined }).trendsFilter).toEqual({ display: 'ActionsBar' })
})
