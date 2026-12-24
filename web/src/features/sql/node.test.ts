import { expect, test } from 'vitest'

import type { Variable } from './api'
import { byRow, choose, intervalOf, overTime } from './chart-data'
import { reasonAgainst } from './display-select'
import { emptyDraft, filtersWithoutTime, fromInsight, isUnknown, quoteName, toInsight, toQuery, usesFilters, variablesIn, withoutVariable } from './node'

const country: Variable = { id: 'v1', name: 'Country', code_name: 'country', type: 'String', default_value: 'DE', values: null, is_multi: false, values_query: null }

test('finds placeholders, but not in comments and quoted text', () => {
  expect(variablesIn("SELECT {variables.a}, '{variables.b}' -- {variables.c}\n, { variables.d }, {variables.a}")).toEqual(['a', 'd'])
  expect(variablesIn("SELECT 'it\\'s', {variables.a}")).toEqual(['a'])
  expect(usesFilters('SELECT 1 /* {filters} */')).toBe(false)
  expect(usesFilters('SELECT 1 WHERE {filters.dateRange.from} < 1')).toBe(true)
})

test('a query has the variables and filters that its text uses', () => {
  const filters = { dateRange: { date_from: '-7d', date_to: null } }
  const draft = { ...emptyDraft('SELECT {variables.country}, {variables.other}'), filters, values: { other: 5, old: 1 } }
  expect(toQuery(draft, [country])).toEqual({
    kind: 'HogQLQuery',
    query: draft.sql,
    variables: {
      v1: { variableId: 'v1', code_name: 'country', value: 'DE' },
      other: { variableId: 'other', code_name: 'other', value: 5 },
    },
  })
  expect(toQuery({ ...draft, sql: 'SELECT 1 WHERE {filters}' }, [])).toMatchObject({ filters })
})

test('an insight keeps what this page does not know', () => {
  const stored = {
    kind: 'DataVisualizationNode',
    source: { kind: 'HogQLQuery', query: 'SELECT 1', modifiers: { a: 1 } },
    display: 'ActionsBar',
    chartSettings: { goalLines: [{ label: 'x', value: 1 }], yAxis: [{ column: 'n', settings: { display: { color: 'red' } } }] },
    tableSettings: { columns: [] },
  }
  const draft = fromInsight(stored)
  expect(draft).toMatchObject({ sql: 'SELECT 1', display: 'ActionsBar', chart: { y: ['n'] } })
  if (!draft) return
  expect(toInsight(draft, [])).toEqual(stored)
  expect(toInsight({ ...draft, sql: 'SELECT 2', chart: { x: 'day', y: ['n'] } }, [])).toMatchObject({
    source: { query: 'SELECT 2', modifiers: { a: 1 } },
    chartSettings: { xAxis: { column: 'day' }, yAxis: stored.chartSettings.yAxis, goalLines: stored.chartSettings.goalLines },
    tableSettings: { columns: [] },
  })
  expect(fromInsight({ kind: 'TrendsQuery', series: [] })).toBeNull()
})

test('a time range needs a column that is the time', () => {
  expect(filtersWithoutTime("SELECT 1 WHERE {filters(plan AS 'plan')}")).toBe(true)
  expect(filtersWithoutTime('SELECT 1 WHERE {filters(joined AS timestamp)}')).toBe(false)
  expect(filtersWithoutTime('SELECT 1 WHERE {filters}')).toBe(false)
})

test('a variable is taken out of the text everywhere', () => {
  expect(withoutVariable('a = {variables.a} OR b = { variables.a } OR {variables.ab}', 'a')).toBe('a =  OR b =  OR {variables.ab}')
})

test('says why columns do not fit a chart', () => {
  const data = { columns: ['event', 'n'], types: ['String', 'UInt64'], rows: [] }
  expect(reasonAgainst('ActionsBarValue', data)).toBeUndefined()
  expect(reasonAgainst('TwoDimensionalHeatmap', data)).toBeUndefined()
  expect(reasonAgainst('ScatterPlot', data)).toMatch(/two numeric columns/)
  expect(reasonAgainst('BoxPlot', data)).toMatch(/six/)
  expect([isUnknown('WorldMap'), isUnknown('BoxPlot'), isUnknown(undefined)]).toEqual([true, false, false])
})

test('names are quoted where SQL needs it', () => {
  expect(['$browser', 'with space', 'a`b'].map(quoteName)).toEqual(['$browser', '`with space`', '`a\\`b`'])
})

test('finds the interval of times', () => {
  expect(intervalOf(['2026-10-24T00:00:00+02:00', '2026-10-25T00:00:00+02:00', '2026-10-26T00:00:00+01:00'])).toBe('day')
  expect(intervalOf(['2026-03-28T00:00:00+01:00', '2026-03-29T00:00:00+01:00', '2026-03-30T00:00:00+02:00'])).toBe('day')
  expect(intervalOf(['2026-01-01', '2026-02-01', '2026-03-01'])).toBe('month')
  expect(intervalOf(['2026-01-05', '2026-01-12'])).toBe('week')
  expect(intervalOf(['2026-01-05T10:00:00Z', '2026-01-05T11:00:00Z'])).toBe('hour')
  expect(intervalOf(['2026-01-05'])).toBe('day')
})

test('rows become series over time', () => {
  const data = {
    columns: ['day', 'browser', 'n'],
    types: ['Date', 'Nullable(String)', 'UInt64'],
    rows: [['2026-01-02', 'a', 3], ['2026-01-01', 'a', 1], ['2026-01-01', null, '2']],
  }
  const choice = choose(data, {})
  expect(choice).toEqual({ x: 'day', y: ['n'], breakdown: 'browser' })
  const { results, notes } = overTime(data, choice)
  expect(results.map(({ label, days, data }) => [label, days, data])).toEqual([
    ['a', ['2026-01-01', '2026-01-02'], [1, 3]],
    ['(empty)', ['2026-01-01', '2026-01-02'], [2, null]],
  ])
  expect(notes).toEqual([])
  expect(overTime(data, { ...choice, breakdown: null }).notes).toHaveLength(1)
})

test('rows become bars, and only as many as can be read', () => {
  const rows = Array.from({ length: 150 }, (_, index) => [`e${index}`, index])
  const data = { columns: ['event', 'n'], types: ['String', 'UInt64'], rows }
  const { results, notes } = byRow(data, choose(data, {}))
  expect(results).toHaveLength(100)
  expect(results[2]).toMatchObject({ label: 'e2', aggregated_value: 2 })
  expect(notes).toHaveLength(1)
})
