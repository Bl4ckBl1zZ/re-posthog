import { expect, test } from 'vitest'

import type { TrendResult } from '@/charts'

import { type Choice, overTime, type Rows } from './chart-data'
import { bytecodeOf, cellColors, colorLook, fitLooks, formatCell, formatOf, goalsOf, isSmooth, legendPlace, matches, pickedLook, pieOf, type Rule, seriesLook, tidy, withUsual } from './looks'
import { emptyDraft, fromInsight, looksOf, toInsight } from './node'

const rule = (next: Partial<Rule>): Rule => ({ id: 'a', templateId: 'greater_than', columnName: 'n', input: '10', color: '#ffadad', colorMode: 'light', bytecode: [], ...next })

test('our own colours follow the theme, and others stay', () => {
  expect(colorLook('#F47230')).toEqual({ slot: 1 })
  expect(colorLook('preset-7')).toEqual({ slot: 5 })
  expect(colorLook('#123456')).toEqual({ color: '#123456' })
  expect(colorLook('url(https://example.com/x)')).toEqual({})
  expect(colorLook(5)).toEqual({})
})

test('formats of PostHog become ours', () => {
  expect(formatOf({ style: 'percent', decimalPlaces: 1 })).toEqual({ kind: 'percentage_scaled', decimals: 1 })
  expect(formatOf({ style: 'short', prefix: '$', suffix: '' })).toEqual({ kind: 'short', prefix: '$' })
  const write = (value: number) => `<${value}>`
  expect(formatCell(5, { style: 'number' }, write)).toBe('<5>')
  expect(formatCell(5, { decimalPlaces: 2, suffix: ' €' }, write)).toBe('5.00 €')
  expect(formatCell('5', { suffix: ' €' }, write)).toBe('5 €')
  expect(formatCell(5, {}, write)).toBeNull()
  expect(formatCell(null, { prefix: '$' }, write)).toBeNull()
})

test('a column says how it is drawn, and a value of the split its colour and name', () => {
  const settings = { formatting: { prefix: '$' }, display: { label: 'Income', color: '#123456', displayType: 'line', yAxisPosition: 'right', trendLine: true, valueLabels: 'hide' } } as const
  expect(seriesLook(settings, 'bar')).toEqual({ color: '#123456', label: 'Income', axis: 1, display: 'line', format: { kind: 'numeric', prefix: '$' }, trend: true, showValues: false })
  expect(seriesLook(settings, 'bar', { look: { color: 'preset-12', label: 'Paid' }, prefix: 'Income - ' })).toEqual({
    slot: 1, label: 'Income - Paid', axis: 1, display: 'line', format: { kind: 'numeric', prefix: '$' },
  })
})

const one = (axis: number, data: (number | null)[], format = formatOf()): TrendResult => ({ label: `s${axis}`, days: [], data, count: 0, look: { axis, format } })

test('the axes have what is stored for their side', () => {
  const look = {
    yAxisAtZero: false,
    leftYAxisSettings: { scale: 'logarithmic', label: 'Orders', showGridLines: false },
    rightYAxisSettings: { startAtZero: true, showTicks: false },
  } as const
  const { axes } = fitLooks([one(0, [1]), one(1, [2], formatOf({ prefix: '$' }))], look, false)
  expect(axes).toMatchObject([
    { log: true, range: { fromZero: false }, name: 'Orders', grid: false, labels: true },
    { log: false, range: { fromZero: true }, grid: true, labels: false, format: { prefix: '$' } },
  ])
  // All on the right: there is only one axis, and it is that one.
  const only = fitLooks([one(1, [2])], look, false)
  expect(only.axes).toHaveLength(1)
  expect(only.axes[0]).toMatchObject({ labels: false })
  expect(only.results[0]?.look?.axis).toBe(0)
})

test('goal lines can follow from the values', () => {
  const results = [one(0, [1, 2, null, 6]), one(1, [1000])]
  const goal = (calculation: 'mean' | 'median' | 'min' | 'max') => goalsOf({ goalLines: [{ label: 'x', value: 0, calculation }] }, results)[0]?.value
  expect([goal('mean'), goal('median'), goal('min'), goal('max')]).toEqual([3, 2, 1, 6])
  expect(goalsOf({ goalLines: [{ label: 'x', value: 50 }] }, [one(0, [0.4], formatOf({ style: 'percent' }))])).toMatchObject([{ label: 'x', value: 0.5 }])
})

test('a goal line has the looks that are stored, and a column can be left out of the total', () => {
  const stored = { label: 'x', value: 5, borderColor: '#123456', displayLabel: false, position: 'start' as const }
  expect(goalsOf({ goalLines: [stored, { label: 'y', value: 6 }] }, [one(0, [1])])).toMatchObject([
    { color: '#123456', hidesLabel: true, labelAt: 'start' },
    { label: 'y', hidesLabel: false },
  ])
  expect(seriesLook({ display: { excludeFromTotal: true } }, 'bar')).toMatchObject({ leftOutOfTotal: true })
  expect(seriesLook({}, 'bar')).not.toHaveProperty('leftOutOfTotal')
  expect(seriesLook({ formatting: { style: 'percent' } }, 'bar')).toMatchObject({ leftOutOfTotal: true })
})

test('without a choice, charts look as in PostHog', () => {
  expect(withUsual({})).toMatchObject({ valueLabelBackground: true, showTotalRow: true, barGap: 0.2 })
  expect(withUsual({ valueLabelBackground: false, showTotalRow: false, barGap: 0 })).toMatchObject({ valueLabelBackground: false, showTotalRow: false, barGap: 0 })
  expect([isSmooth({}), isSmooth({ chartStyle: { curve: 'linear' } })]).toEqual([true, false])
  expect(['ActionsPie', 'ActionsProportionBar', 'ActionsBar'].map(legendPlace)).toEqual(['right', 'bottom', 'top'])
  expect(pieOf({})).toEqual({ sliceContent: 'values', valueDisplay: 'absolute', showTotal: true })
  // The total belongs to the values, unless somebody says so.
  expect(pieOf({ pie: { sliceContent: 'labels' } }).showTotal).toBe(false)
  expect(pieOf({ pie: { sliceContent: 'labels' }, showPieTotal: true }).showTotal).toBe(true)
  expect(pieOf({ pie: { sliceContent: 'none' } }, true).showTotal).toBe(true)
})

test('a pie that somebody chooses has names, and what is stored stays', () => {
  expect(pickedLook({}, 'ActionsPie')).toEqual({ pie: { sliceContent: 'labels' } })
  expect(pickedLook({}, 'ActionsDonut')).toEqual({ pie: { sliceContent: 'labels', showTotal: true } })
  expect(pickedLook({ pie: { sliceContent: 'none', showTotal: false } }, 'ActionsDonut')).toEqual({ pie: { sliceContent: 'none', showTotal: false } })
  expect(pickedLook({}, 'ActionsBar')).toEqual({})
})

test('rules compare as the type of the column says', () => {
  expect(matches(rule({}), 11, 'UInt64')).toBe(true)
  expect(matches(rule({}), '9', 'Decimal(10, 2)')).toBe(false)
  expect(matches(rule({ input: '' }), 11, 'UInt64')).toBe(false)
  expect(matches(rule({}), null, 'Nullable(UInt64)')).toBe(false)
  expect(matches(rule({ templateId: 'is_null' }), null, 'Nullable(UInt64)')).toBe(true)
  expect(matches(rule({ templateId: 'equals', input: 'paid' }), 'paid', 'String')).toBe(true)
  expect(matches(rule({ templateId: 'equals', input: 'TRUE' }), true, 'Bool')).toBe(true)
  expect(matches(rule({ templateId: 'less_than', input: '2026-01-02' }), '2026-01-01T23:00:00+02:00', 'DateTime')).toBe(true)
  expect(bytecodeOf('greater_than')).toEqual(['_H', 1, 32, 'input', 1, 1, 32, 'value', 1, 1, 13, 38])
  expect(bytecodeOf('is_null')).toEqual(['_H', 1, 31, 32, 'value', 1, 1, 11, 38])
})

test('the first rule that fits gives the colour', () => {
  const rules = [rule({}), rule({ input: '5', color: '#222222', colorMode: 'dark' })]
  expect(cellColors(rules, 'n', 11, 'UInt64')).toEqual({ background: 'light-dark(rgb(255, 173, 173), rgb(178, 96, 96))', color: 'light-dark(#000, #fff)' })
  expect(cellColors(rules, 'n', 7, 'UInt64')?.background).toBe('light-dark(rgb(111, 111, 111), rgb(34, 34, 34))')
  expect(cellColors(rules, 'n', 1, 'UInt64')).toBeUndefined()
  expect(cellColors(rules, 'other', 11, 'UInt64')).toBeUndefined()
})

test('a split has its looks by value, also for no value', () => {
  const data: Rows = { columns: ['day', 'plan', 'n'], types: ['Date', 'Nullable(String)', 'UInt64'], rows: [['2026-01-01', 'pro', 1], ['2026-01-01', null, 2]] }
  const choice: Choice = { x: 'day', y: ['n'], breakdown: 'plan' }
  const look = { resultCustomizations: { pro: { label: 'Pro plan', customColor: '#123456' }, $$_posthog_breakdown_null_$$: { color: 'preset-3' } } }
  const { results } = overTime(data, choice, { look, columns: {}, kind: 'line' })
  expect(results.map((one) => one.look)).toMatchObject([{ label: 'Pro plan', color: '#123456' }, { slot: 2 }])
  expect(overTime(data, { ...choice, breakdown: null }).results[0]?.data).toEqual([3])
})

test('changes of the looks are stored as PostHog stores them', () => {
  const stored = {
    kind: 'DataVisualizationNode',
    source: { kind: 'HogQLQuery', query: 'SELECT 1' },
    display: 'ScatterPlot',
    chartSettings: { xAxis: { column: 'a' }, yAxis: [{ column: 'n', settings: { display: { color: '#123456' } } }], scatter: { size: 'n' }, yAxisAtZero: true },
    tableSettings: { transpose: true, columns: [{ column: 'n' }] },
  }
  const draft = fromInsight(stored)!
  // What is not drawn here stays as it is.
  expect(toInsight(draft, [])).toEqual(stored)
  const { look, columns } = looksOf(draft)
  const changed = toInsight({ ...draft, display: 'ActionsBar', chart: { ...draft.chart, look: { ...look, yAxisAtZero: undefined }, columns: { ...columns, n: { display: { label: 'N' } } } } }, [])
  expect(changed).toMatchObject({ display: 'ActionsBar', chartSettings: { scatter: { size: 'n' }, xAxis: { column: 'a' }, yAxis: [{ column: 'n', settings: { display: { label: 'N' } } }] } })
  expect(looksOf(emptyDraft())).toEqual({ look: {}, columns: {}, table: {} })
  expect(looksOf({ chart: {}, base: { kind: 'DataVisualizationNode', chartSettings: 'x', tableSettings: [1] } })).toEqual({ look: {}, columns: {}, table: {} })
  expect(tidy({ a: undefined, b: { c: undefined }, d: 0 })).toEqual({ d: 0 })
})
