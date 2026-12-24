import { expect, test } from 'vitest'

import type { PathsLink } from '@/charts'

import { canBreakDown, toBreakdown } from './breakdown-editor'
import { withTags } from './bulk'
import { pointsAtOwnThings } from './copy-to-project'
import { type DetailColumn, detailsData, sortDetails } from './details-table'
import { cleanFormula } from './formulas'
import { searchOf } from './kinds'
import { newInsightLink } from './links'
import { changedLooks } from './options'
import { funnelTo, isMixed, wayTo } from './path-menu'
import { actorsTable } from './people-api'
import { endOfPeriod, eventsBehind } from './people-links'
import { presetQuery } from './presets'
import { defaultQuery, type InsightQuery } from './query'
import { withReadableNames } from './readable'
import { headOf, sumOf } from './results-table'
import { readSource } from './source-editor'
import { axisExtras, goalExtras, isLeftOut, pieExtras } from './sql-extras'

const trends = defaultQuery('TrendsQuery')

test('tables sort numbers and names, and what is missing stays last', () => {
  interface Row {
    name: string
    n: number | null
  }
  const columns: DetailColumn<Row>[] = [
    { id: 'name', name: 'Name', cell: ({ name }) => name, value: ({ name }) => name },
    { id: 'n', name: 'Count', group: 'Step 1', cell: ({ n }) => n, value: ({ n }) => n, text: ({ n }) => `${n ?? '–'} persons` },
    { id: 'colour', name: 'Colour', cell: () => null },
  ]
  const rows: Row[] = [
    { name: 'b10', n: 2 },
    { name: 'b9', n: null },
    { name: 'a', n: 30 },
  ]
  const names = (order: string | undefined) => sortDetails(rows, columns, order).map(({ name }) => name)
  expect(names(undefined)).toEqual(['b10', 'b9', 'a'])
  expect(names('name')).toEqual(['a', 'b9', 'b10'])
  expect(names('n')).toEqual(['b10', 'a', 'b9'])
  expect(names('-n')).toEqual(['a', 'b10', 'b9'])
  // A column without values is not in the file.
  expect(detailsData(rows, columns, '-n')).toMatchObject({
    columns: ['Name', 'Step 1: Count'],
    rows: [[{ raw: 'a' }, { raw: 30, text: '30 persons' }], [{ raw: 'b10' }, { raw: 2 }], [{ raw: 'b9' }, { raw: null }]],
  })
})

test('a series is summed up in three ways', () => {
  const result = { data: [1, null, 2, 9], count: 12, aggregated_value: 7 }
  expect(sumOf(result, 'total', false)).toBe(12)
  expect(sumOf(result, 'average', false)).toBe(4)
  expect(sumOf(result, 'median', false)).toBe(2)
  expect(sumOf({ ...result, data: [1, 2] }, 'median', false)).toBe(1.5)
  expect(sumOf({ ...result, data: [null] }, 'total', false)).toBeNull()
  // What the server has counted for the whole time, which can be other people than those of the days.
  expect(sumOf(result, 'average', true)).toBe(7)
})

test('heads of columns say the period', () => {
  expect(headOf('2026-12-24', 'day')).toBe('24 Dec')
  expect(headOf('2026-12-24T14:00:00+01:00', 'hour')).toBe('24 Dec, 14:00')
  expect(headOf('2026-12-01', 'month')).toBe('Dec 2026')
  expect(headOf('Week 3', 'week')).toBe('Week 3')
})

test('the events behind a point', () => {
  const query: InsightQuery = {
    ...trends,
    filterTestAccounts: true,
    properties: [{ type: 'event', key: 'plan', operator: 'exact', value: ['pro'] }],
    breakdownFilter: { breakdowns: [{ property: '$browser', type: 'event' }] },
  }
  const source = { kind: 'InsightActorsQuery', source: query, day: '2026-12-01', series: 0, breakdown: 'Chrome' }
  expect(eventsBehind(source)).toEqual({
    event: '$pageview',
    filters: [
      { type: 'event', key: 'plan', operator: 'exact', value: ['pro'] },
      { type: 'event', key: '$browser', operator: 'exact', value: ['Chrome'] },
    ],
    date_from: '2026-12-01',
    date_to: '2026-12-01',
    without_tests: true,
  })
  expect(eventsBehind({ ...source, breakdown: '$$_posthog_breakdown_null_$$' })?.filters?.at(-1)).toEqual({ type: 'event', key: '$browser', operator: 'is_not_set' })
  // The list of events cannot ask for these.
  expect(eventsBehind({ ...source, breakdown: '$$_posthog_breakdown_other_$$' })).toBeNull()
  expect(eventsBehind({ ...source, compare: 'previous' })).toBeNull()
  expect(eventsBehind({ kind: 'InsightActorsQuery', source: defaultQuery('RetentionQuery') })).toBeNull()
  expect(endOfPeriod('2026-12-31', 'month')).toBe('2027-01-30')
  expect(endOfPeriod('2026-12-01', 'week')).toBe('2026-12-07')
  expect(endOfPeriod('2026-12-01T09:00:00', 'hour')).toBe('2026-12-01T09:59:59')
})

test('a file of people has a column for each property', () => {
  const { columns, rows } = actorsTable([
    { id: '1', distinct_ids: ['ada'], properties: { $browser: 'Chrome', plan: 'pro' } },
    { id: '2', properties: { plan: null, seats: 3 } },
  ])
  expect(columns).toEqual(['id', 'distinct_id', 'properties.plan', 'properties.seats', 'properties.$browser'])
  expect(rows.map((row) => row.map(({ raw }) => raw))).toEqual([
    ['1', 'ada', 'pro', null, 'Chrome'],
    ['2', null, null, 3, null],
  ])
})

test('the way to a page is a funnel', () => {
  const link = (source: string, target: string, value: number): PathsLink => ({ source, target, value, average_conversion_time: 1 })
  const links = [link('1_/', '2_/pricing', 5), link('1_/docs', '2_/pricing', 9), link('2_/pricing', '3_signed up', 3), link('2_...', '3_signed up', 1)]
  expect(wayTo(links, '3_signed up')).toEqual(['1_/docs', '2_/pricing', '3_signed up'])
  expect(wayTo(links, '1_/')).toEqual(['1_/'])
  expect(isMixed('2_...')).toBe(true)
  const paths: InsightQuery = { ...defaultQuery('PathsQuery'), pathsFilter: { includeEventTypes: ['$pageview', 'custom_event'] }, filterTestAccounts: true }
  const funnel = funnelTo(paths, links, '3_signed up')
  expect(funnel).toMatchObject({ kind: 'FunnelsQuery', dateRange: paths.dateRange, filterTestAccounts: true })
  expect(funnel.series).toMatchObject([
    { event: '$pageview', custom_name: '/docs', properties: [{ key: '$pathname', value: ['/docs'] }] },
    { event: '$pageview', custom_name: '/pricing' },
    { event: 'signed up' },
  ])
})

test('results have names that people know, but chosen ones stay', () => {
  const query: InsightQuery = { ...trends, series: [{ kind: 'EventsNode', event: '$pageview' }, { kind: 'EventsNode', event: '$pageview', custom_name: 'Ours' }, { kind: 'EventsNode', event: 'paid' }] }
  const results = [{ label: '$pageview', order: 0 }, { label: '$pageview', order: 1, custom_name: 'Ours' }, { label: 'paid', order: 2 }]
  expect(withReadableNames(query, results).map(({ custom_name }) => custom_name)).toEqual(['Pageview', 'Ours', undefined])
  const formula: InsightQuery = { ...query, trendsFilter: { formulaNodes: [{ formula: 'A + B' }] } }
  expect(withReadableNames(formula, results)).toBe(results)
})

test('ready forms of trends count people', () => {
  expect(presetQuery('WorldMap', true, '$pageview')).toMatchObject({
    kind: 'TrendsQuery',
    filterTestAccounts: true,
    series: [{ event: '$pageview', math: 'dau' }],
    trendsFilter: { display: 'WorldMap' },
    breakdownFilter: { breakdown: '$geoip_country_code', breakdown_type: 'person' },
  })
  expect(presetQuery('BoldNumber', false, null)).not.toHaveProperty('breakdownFilter')
  expect(presetQuery('ActionsBar', false, '$pageview')).toBeNull()
  expect(presetQuery(undefined, false, '$pageview')).toBeNull()
  expect(searchOf('ActionsPie')).toEqual({ type: 'TRENDS', display: 'ActionsPie' })
  expect(searchOf('PATHS')).toEqual({ type: 'PATHS' })
})

test('a new insight opens where it can be edited', () => {
  expect(newInsightLink(1, { kind: 'InsightVizNode', source: trends }, { dashboard: 3 })).toMatch(/^\/project\/1\/insights\/new\?q=.*dashboard=3/)
  expect(newInsightLink(1, { kind: 'HogQLQuery', query: 'select 1' })).toMatch(/^\/project\/1\/sql\?q=/)
})

test('a formula has only what a formula can have', () => {
  expect(cleanFormula('a / b;$ * 100')).toBe('A / B * 100')
})

test('counts the looks that are not as usual', () => {
  expect(changedLooks(trends)).toBe(0)
  expect(changedLooks({ ...trends, trendsFilter: { showLegend: false, yAxisStartAtZero: true, metricShowChange: true } })).toBe(0)
  expect(changedLooks({ ...trends, trendsFilter: { showLegend: true, yAxisStartAtZero: false, chartStyle: { curve: 'linear' } } })).toBe(3)
})

test('what is picked becomes a breakdown', () => {
  const item = { name: 'x', value: 'plan' }
  expect(toBreakdown({ ...item, group: 'person_properties' })).toEqual({ property: 'plan', type: 'person' })
  expect(toBreakdown({ ...item, group: 'group_properties', groupTypeIndex: 2 })).toEqual({ property: 'plan', type: 'group', group_type_index: 2 })
  expect(toBreakdown({ ...item, group: 'feature_flags' })).toEqual({ property: '$feature/plan', type: 'event' })
  expect(toBreakdown({ ...item, group: 'actions' })).toBeNull()
  expect(toBreakdown({ ...item, value: 'text', group: 'elements' })).toEqual({ property: 'text', type: 'element' })
  // The server cannot split by it.
  expect(canBreakDown({ ...item, value: 'selector', group: 'elements' })).toBe(false)
  expect(canBreakDown({ ...item, value: 'selector', group: 'event_properties' })).toBe(true)
})

test('tags are added to those that are there', () => {
  expect(withTags(['a', 'b'], ['b', 'c'], ['a'])).toEqual(['b', 'c'])
  expect(withTags([], ['a'], ['a'])).toEqual([])
})

test('says when a copy needs other actions or cohorts', () => {
  expect(pointsAtOwnThings(trends)).toBe(false)
  expect(pointsAtOwnThings({ ...trends, series: [{ kind: 'ActionsNode', id: 1 }] })).toBe(true)
  expect(pointsAtOwnThings({ ...trends, breakdownFilter: { breakdown: [2], breakdown_type: 'cohort' } })).toBe(true)
  expect(pointsAtOwnThings(null)).toBe(false)
})

test('the source must be a query', () => {
  expect(readSource('{"kind": "TrendsQuery"}')).toEqual({ kind: 'TrendsQuery' })
  expect(readSource('[]')).toContain('not an object')
  expect(readSource('{}')).toContain('kind')
  expect(typeof readSource('{')).toBe('string')
})

test('the looks of an SQL chart are read from what PostHog stores', () => {
  expect(axisExtras({})).toMatchObject({ leftBorder: true, openEnd: false, barGap: undefined })
  expect(
    axisExtras({ xAxisDateFormat: 'MMM D', xAxisTickRotation: 45, showXAxisTicks: false, showYAxisBorder: false, valueLabelPosition: 'center', valueLabelFontSize: 14, showTotalRow: true, showLastPointAsIncomplete: true }),
  ).toMatchObject({ bottomAxis: { dates: 'MMM D', rotation: 45, labels: false }, leftBorder: false, valueLook: { position: 'center', size: 14 }, showTotal: true, openEnd: true })
  expect(pieExtras({ showPieTotal: true, pie: { valueDisplay: 'absolute', sliceContent: 'values' } })).toEqual({ total: true, showValues: true, names: false, labels: true })
  // The newer setting counts more.
  expect(pieExtras({ showPieTotal: true, pie: { showTotal: false } }).total).toBe(false)
  expect(isLeftOut({ excludeFromTotal: true })).toBe(true)
  expect(goalExtras({ borderColor: 'red', displayLabel: false, position: 'start' })).toEqual({ color: 'red', hidesLabel: true, labelAt: 'start' })
  expect(goalExtras({ label: 'Goal' })).toEqual({ color: undefined, hidesLabel: false, labelAt: undefined })
})
