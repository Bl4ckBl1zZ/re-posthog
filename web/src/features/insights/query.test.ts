import { expect, test } from 'vitest'

import serverQueries from '../../../../fixtures/insights/editor-queries.json'
import { funnelActors, pathActors, retentionActors, trendActors } from './actors'
import {
  defaultQuery,
  describeQuery,
  type InsightQuery,
  KINDS,
  runnable,
  sourceOf,
  switchKind,
  typeOf,
  whatIsMissing,
  withDisplay,
  withSource,
} from './query'

const trends: InsightQuery = {
  ...defaultQuery('TrendsQuery'),
  dateRange: { date_from: '-90d' },
  filterTestAccounts: true,
  series: [
    { kind: 'EventsNode', event: 'order placed', math: 'avg', math_property: 'amount' },
    { kind: 'ActionsNode', id: 3, name: 'Signed up' },
  ],
}

test('another kind keeps events, dates and filters', () => {
  const funnel = switchKind(trends, 'FunnelsQuery')
  expect(funnel).toMatchObject({ kind: 'FunnelsQuery', dateRange: { date_from: '-90d' }, filterTestAccounts: true })
  // An average has no meaning in a step.
  expect(funnel.series).toEqual([
    { kind: 'EventsNode', event: 'order placed' },
    { kind: 'ActionsNode', id: 3, name: 'Signed up' },
  ])
  expect(funnel).not.toHaveProperty('trendsFilter')
  expect(switchKind(trends, 'LifecycleQuery').series).toHaveLength(1)
  expect(switchKind(trends, 'StickinessQuery').series?.[0]).toMatchObject({ math: 'dau' })
  const retention = switchKind(trends, 'RetentionQuery')
  expect(retention.retentionFilter?.targetEntity).toMatchObject({ id: 'order placed', type: 'events' })
  expect(switchKind(retention, 'TrendsQuery').series).toEqual([{ kind: 'EventsNode', event: 'order placed' }])
})

test('only finished queries run', () => {
  for (const { kind } of KINDS) {
    const missing = whatIsMissing(defaultQuery(kind))
    expect(missing, kind).toBe(kind === 'FunnelsQuery' ? 'Add at least two steps.' : null)
  }
  const unfinished: InsightQuery = { ...trends, series: [{ kind: 'EventsNode', event: 'a', math: 'sum' }] }
  expect(runnable(unfinished)).toBeNull()
  const open: InsightQuery = {
    ...trends,
    properties: [{ type: 'event', key: 'plan', operator: 'exact', value: null }],
    trendsFilter: { formulaNodes: [{ formula: 'A / B' }, { formula: ' ' }] },
  }
  expect(runnable(open)).not.toHaveProperty('properties')
  expect(runnable(open)?.trendsFilter).toEqual({ formulaNodes: [{ formula: 'A / B' }] })
})

test('how it is drawn does not calculate again', () => {
  const drawn: InsightQuery = { ...trends, trendsFilter: { display: 'ActionsLineGraph', yAxisScaleType: 'log10', goalLines: [] } }
  expect(runnable(drawn)).toEqual(runnable(trends))
})

test('the node around a query stays', () => {
  const stored = { kind: 'InsightVizNode', source: trends, full: true }
  expect(withSource(stored, defaultQuery('PathsQuery'))).toMatchObject({ kind: 'InsightVizNode', full: true, source: { kind: 'PathsQuery' } })
  expect(withSource(null, trends)).toEqual({ kind: 'InsightVizNode', source: trends })
  expect(sourceOf(trends)).toBe(trends)
  expect(typeOf({ kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: 'select 1' } })).toBe('SQL')
  expect(typeOf(null)).toBe('JSON')
  expect(describeQuery(stored)).toBe('order placed, Signed up')
})

test('the persons behind a value', () => {
  const result = { label: 'order placed', data: [1], days: ['2026-12-01'], count: 1, order: 1, breakdown_value: 'Chrome' }
  const point = { result, resultIndex: 0, index: 0, day: '2026-12-01', value: 1 }
  expect(trendActors(trends, point)?.source).toEqual({
    kind: 'InsightActorsQuery',
    source: trends,
    day: '2026-12-01',
    series: 1,
    breakdown: 'Chrome',
  })
  const unfinished: InsightQuery = { ...trends, properties: [{ type: 'event', key: 'plan', operator: 'exact', value: null }] }
  expect(trendActors(unfinished, point)?.source.source).toEqual(trends)
  const compared = { ...trends, compareFilter: { compare: true } }
  expect(trendActors(compared, { ...point, result: { ...result, compare_label: 'previous' } })?.source).toMatchObject({ compare: 'previous' })
  expect(trendActors({ ...trends, trendsFilter: { formula: 'A+B' } }, point)).toBeNull()

  const funnel = defaultQuery('FunnelsQuery')
  const step = { step: 1, breakdown_value: undefined, compare_label: 'current' as const, count: 5 }
  expect(funnelActors.step(funnel, { ...step, converted: true }).source).toEqual({ kind: 'FunnelsActorsQuery', source: funnel, funnelStep: 2 })
  expect(funnelActors.step(funnel, { ...step, converted: false }).source).toMatchObject({ funnelStep: -2 })

  // The third row is the first period of the second value.
  const row = (breakdown_value: string) => ({ date: '2026-12-01T00:00:00Z', label: 'Day 0', values: [], breakdown_value })
  const rows = [row('Mobile'), row('Mobile'), row('Desktop')]
  const actors = retentionActors(rows)(defaultQuery('RetentionQuery'), { result: rows[2]!, cohort: 2, period: 1, count: 3 })
  expect(actors.title).toBe('Started on 2026-12-01 · Desktop')
  expect(actors.source).toMatchObject({ interval: 0, breakdown: 'Desktop' })

  const link = { source: '1_/', target: '2_/pricing', value: 3, average_conversion_time: 1 }
  const paths = pathActors(defaultQuery('PathsQuery'), { kind: 'link', link })
  expect(paths.title).toBe('/ → /pricing')
  expect(paths.source).toMatchObject({ source: { pathsFilter: { pathStartKey: '1_/', pathEndKey: '2_/pricing', stepLimit: 5 } } })
})

/** `crates/api/tests/insights/editor.rs` sends these to the real server. */
test('the queries that the server is tested with are those of the editor', () => {
  const steps: InsightQuery = {
    ...switchKind(defaultQuery('TrendsQuery'), 'FunnelsQuery'),
    series: [
      { kind: 'EventsNode', event: '$pageview' },
      { kind: 'EventsNode', event: 'order placed' },
    ],
  }
  const trend = defaultQuery('TrendsQuery')
  const queries = {
    trends: trend,
    number: withDisplay(trend, 'BoldNumber'),
    map: withDisplay(trend, 'WorldMap'),
    detailed: {
      ...trend,
      series: steps.series,
      trendsFilter: { ...trend.trendsFilter, formulaNodes: [{ formula: 'A / B', custom_name: 'Ratio' }] },
      breakdownFilter: { breakdowns: [{ property: '$browser', type: 'event' }] },
      compareFilter: { compare: true },
      filterTestAccounts: true,
      properties: { type: 'AND', values: [{ type: 'AND', values: [{ type: 'event', key: '$browser', operator: 'exact', value: ['Firefox'] }] }] },
    } satisfies InsightQuery,
    funnel: steps,
    funnel_trend: { ...steps, funnelsFilter: { funnelVizType: 'trends' }, interval: 'day' } satisfies InsightQuery,
    funnel_time: { ...steps, funnelsFilter: { funnelVizType: 'time_to_convert' } },
    retention: defaultQuery('RetentionQuery'),
    paths: defaultQuery('PathsQuery'),
    stickiness: defaultQuery('StickinessQuery'),
    lifecycle: defaultQuery('LifecycleQuery'),
  }
  const sent = Object.fromEntries(Object.entries(queries).map(([name, query]) => [name, runnable(query)]))
  expect(sent).toEqual(serverQueries)
})
