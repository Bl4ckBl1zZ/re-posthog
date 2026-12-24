import { describe, expect, test } from 'vitest'

import type { Alert } from './api'
import { factsOf, fromStepChoice, kindOf, stepChoices, toStepChoice } from './insight-facts'
import { changes, columnsOf, previewOf } from './preview'
import { type AlertValues, difference, monitorProblem, quietParts, quietProblem, toInput, toValues } from './values'

const event = (name: string, custom_name?: string) => ({ kind: 'EventsNode', event: name, ...(custom_name && { custom_name }) })
const trends = (more: object = {}) => ({
  kind: 'InsightVizNode',
  source: { kind: 'TrendsQuery', series: [event('$pageview', 'Visits'), event('order placed', 'Orders')], interval: 'day', ...more },
})
const TRENDS = factsOf(trends())
const SQL = factsOf({ kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: 'select 1' } })
const funnel = (steps: number, more: object = {}) =>
  factsOf({ kind: 'FunnelsQuery', series: Array.from({ length: steps }, (_, index) => event('x', `Step ${index + 1}`)), ...more })

const values = (change: Partial<AlertValues> = {}): AlertValues => ({ ...toValues(null, 'me'), name: 'A', insight: 1, ...change })
const answer = (results: unknown, columns: string[] | null = null) => ({
  results,
  columns,
  types: null,
  hasMore: false,
  is_cached: false,
  last_refresh: '2026-12-24T10:00:00Z',
  timezone: 'UTC',
})

describe('the insight', () => {
  test('is inside of its nodes', () => {
    expect(kindOf(trends())).toBe('TrendsQuery')
    expect(kindOf({ kind: 'PathsQuery' })).toBeNull()
    expect(kindOf({ kind: 'FunnelsQuery', funnelsFilter: { funnelVizType: 'time_to_convert' } })).toBeNull()
    expect(kindOf(null)).toBeNull()
  })

  test('gives names to its series and formulas', () => {
    expect(TRENDS.series.map(({ label }) => label)).toEqual(['A - Visits', 'B - Orders'])
    expect(factsOf(trends({ trendsFilter: { formula: 'A+B' } })).series).toEqual([{ value: '0', label: 'Formula (A+B)' }])
    expect(TRENDS.isOverTime).toBe(true)
    expect(factsOf(trends({ trendsFilter: { display: 'BoldNumber' } })).isOverTime).toBe(false)
    expect(factsOf(trends({ breakdownFilter: { breakdown: '$browser' } })).hasBreakdown).toBe(true)
  })

  test('has a choice for each part of a funnel', () => {
    expect(stepChoices(funnel(2).steps).map(({ label }) => label)).toEqual(['Step 1 → Step 2'])
    expect(stepChoices(funnel(4).steps).map(({ value }) => value)).toEqual(['prev:1', 'prev:2', 'prev:3', 'start:2', 'overall'])
    for (const { value } of stepChoices(funnel(4).steps)) expect(toStepChoice(fromStepChoice(value), 4)).toBe(value)
    // The first step from the start and from the one before is the same.
    expect(toStepChoice({ metric: 'conversion_from_start', funnel_step: 1 }, 4)).toBe('prev:1')
  })
})

describe('what is sent', () => {
  test('keeps settings that the form does not know', () => {
    const alert = {
      name: 'Too few',
      insight: { id: 7, short_id: 'x', name: 'x' },
      subscribed_users: [],
      condition: { type: 'absolute_value' },
      threshold: null,
      config: { type: 'HogQLAlertConfig', column: 'n', evaluation: 'any_row', label_column: 'day', once: true, cooldown_minutes: 30 },
      detector_config: { type: 'mad', threshold: 0.9, window: 40, preprocessing: { diffs_n: 1, lags_n: 2 } },
      calculation_interval: 'daily',
      evaluation_delay_intervals: 0,
      schedule_start_time: null,
      schedule_restriction: { blocked_windows: [{ start: '22:00', end: '06:00' }, { start: '12:00', end: '13:00' }] },
      skip_weekend: false,
      enabled: true,
    } as unknown as Alert
    const input = toInput(toValues(alert, 'me'), SQL, alert)
    expect(input).toMatchObject({
      config: alert.config,
      detector_config: alert.detector_config,
      schedule_restriction: alert.schedule_restriction,
    })
    expect(toInput({ ...toValues(alert, 'me'), once: false }, SQL, alert).config).toMatchObject({ once: false, cooldown_minutes: 30 })
    expect(difference(input, { ...input, name: 'before' })).toEqual({ name: 'Too few' })
  })

  test('percent is a part of one on the server', () => {
    const input = toInput(values({ condition: 'relative_increase', percent: true, lower: '-5', upper: '7' }), TRENDS, null)
    expect(input.threshold?.configuration).toEqual({ type: 'percentage', bounds: { lower: -0.05, upper: 0.07 } })
  })

  test('has only what fits the settings', () => {
    const decrease = toInput(values({ condition: 'relative_decrease', upper: '5', ongoing: true, delay: '2' }), TRENDS, null)
    expect(decrease.config).toMatchObject({ check_ongoing_interval: false })
    expect(decrease.evaluation_delay_intervals).toBe(2)
    const ongoing = toInput(values({ upper: '5', ongoing: true, delay: '2' }), TRENDS, null)
    expect(ongoing.config).toMatchObject({ check_ongoing_interval: true })
    expect(ongoing.evaluation_delay_intervals).toBe(0)
    expect(toInput(values({ step: 'prev:2', upper: '5' }), funnel(4), null).config).toMatchObject({
      metric: 'conversion_from_previous',
      funnel_step: 2,
    })
    const iqr = toInput(values({ mode: 'detector', detector: 'iqr', multiplier: '3', smoothing: '4' }), TRENDS, null)
    expect(iqr).toMatchObject({
      threshold: null,
      detector_config: { type: 'iqr', multiplier: 3, window: 90, preprocessing: { diffs_n: 1, smooth_n: 4 } },
    })
    expect(iqr.detector_config).not.toHaveProperty('threshold')
  })
})

test('says what is missing', () => {
  expect(monitorProblem(values({ name: ' ' }), TRENDS)).toBe('Enter an alert name.')
  expect(monitorProblem(values(), TRENDS)).toBe('Enter at least one threshold.')
  expect(monitorProblem(values({ lower: '5', upper: '2' }), TRENDS)).toBe('"Less than" must be below "More than".')
  expect(monitorProblem(values({ lower: '5' }), TRENDS)).toBeUndefined()
  expect(monitorProblem(values({ mode: 'detector', window: '2' }), TRENDS)).toBe('The window size must be 5 to 1000.')
})

test('quiet times', () => {
  expect(quietProblem([{ start: '22:00', end: '07:00' }])).toBeNull()
  expect(quietProblem([{ start: '22:00', end: '22:10' }])).toMatchObject({ index: 0 })
  expect(quietProblem([{ start: '00:00', end: '12:00' }, { start: '12:00', end: '00:00' }])).toMatchObject({ index: null })
  expect(quietParts([{ start: '18:00', end: '06:00' }])).toEqual([
    { from: 0.75, to: 1 },
    { from: 0, to: 0.25 },
  ])
})

describe('the preview', () => {
  const line = (label: string, data: number[]) => ({ label, data, days: data.map((_, index) => `2026-12-0${index + 1}`), count: 0 })

  test('leaves out the period that is not over, and counts how often it would have fired', () => {
    const results = [line('Visits', [10, 50, 10, 60, 1]), line('Orders', [1, 1, 1, 1, 1])]
    const preview = previewOf(answer(results), values({ upper: '40' }), TRENDS)
    expect(preview).toMatchObject({ periods: 4, fired: 2, judged: [{ value: 60 }], breaching: [{ value: 60 }] })
    expect(previewOf(answer(results), values({ upper: '40', delay: '1' }), TRENDS)).toMatchObject({ periods: 3, breaching: [] })
    expect(previewOf(answer(results), values({ upper: '40', ongoing: true }), TRENDS).periods).toBe(5)
    expect(previewOf(answer(results), values({ upper: '0', series: '1' }), TRENDS).judged).toMatchObject([{ value: 1 }])
  })

  test('compares with the period before', () => {
    expect(changes([10, 15, 0, 4], 'relative_increase', true)).toEqual([null, 50, -100, null])
    expect(changes([10, 15], 'relative_decrease', false)).toEqual([null, -5])
  })

  test('judges rows of SQL', () => {
    const table = answer([['a', 1], ['b', '7'], ['c', 3]], ['name', 'n'])
    expect(columnsOf(table)).toEqual({ all: ['name', 'n'], numbers: ['n'] })
    expect(previewOf(table, values({ upper: '5' }), SQL).breaching).toEqual([])
    expect(previewOf(table, values({ upper: '5', rows: 'any_row', labelColumn: 'name' }), SQL).breaching).toEqual([{ label: 'b', value: 7 }])
    expect(previewOf(table, values({ lower: '2', rows: 'first_row' }), SQL).breaching).toEqual([{ label: 'Row 1', value: 1 }])
  })

  test('takes the conversion between two steps', () => {
    const steps = [100, 50, 10].map((count, order) => ({ name: `Step ${order + 1}`, order, count, average_conversion_time: null, median_conversion_time: null }))
    const at = (step: string) => previewOf(answer(steps), values({ step, lower: '15' }), funnel(3))
    expect(at('overall')).toMatchObject({ isPercent: true, breaching: [{ value: 10 }] })
    expect(at('prev:2')).toMatchObject({ judged: [{ value: 20 }], breaching: [] })
  })
})
