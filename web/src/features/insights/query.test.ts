import { expect, test } from 'vitest'

import serverQueries from '../../../../fixtures/insights/editor-queries.json'
import { funnelActors, pathActors, pathsAround, retentionActors, trendActors } from './actors'
import type { SeriesNode } from '@/components/series/series'

import {
  defaultQuery,
  describeQuery,
  type InsightQuery,
  KINDS,
  newQuery,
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

test('another kind keeps the interval, breakdown, comparison and looks that it has too', () => {
  const rich: InsightQuery = {
    ...trends,
    interval: 'week',
    breakdownFilter: { breakdowns: [{ property: '$browser', type: 'event' }, { property: '$os', type: 'event' }] },
    compareFilter: { compare: true },
    trendsFilter: { display: 'ActionsBar', showLegend: true, showValuesOnSeries: true, yAxisScaleType: 'log10' },
  }
  const funnel = switchKind(rich, 'FunnelsQuery')
  expect(funnel).toMatchObject({ interval: 'week', compareFilter: { compare: true }, funnelsFilter: { funnelVizType: 'steps', showLegend: true, showValuesOnSeries: true } })
  // A funnel takes one property.
  expect(JSON.stringify(funnel.breakdownFilter)).toContain('$browser')
  expect(JSON.stringify(funnel.breakdownFilter)).not.toContain('$os')
  const lifecycle = switchKind(rich, 'LifecycleQuery')
  expect(lifecycle).toMatchObject({ interval: 'week', lifecycleFilter: { showLegend: true } })
  expect(lifecycle).not.toHaveProperty('breakdownFilter')
  expect(lifecycle).not.toHaveProperty('compareFilter')
  expect(switchKind(rich, 'PathsQuery')).not.toHaveProperty('interval')
  // Only trends have minutes.
  expect(switchKind({ ...rich, interval: 'minute' }, 'StickinessQuery').interval).toBe('hour')
})

test('going back to a kind brings back what only it has', () => {
  const steps: SeriesNode[] = [{ kind: 'EventsNode', event: 'order placed' }, { kind: 'EventsNode', event: 'paid' }]
  const funnel: InsightQuery = { ...defaultQuery('FunnelsQuery'), series: steps, funnelsFilter: { funnelVizType: 'steps', funnelWindowInterval: 3 } }
  const retention = switchKind(funnel, 'RetentionQuery')
  expect(retention.retentionFilter).toMatchObject({ targetEntity: { id: 'order placed' }, returningEntity: { id: 'paid' } })
  const back = switchKind({ ...retention, dateRange: { date_from: '-14d' } }, 'FunnelsQuery', funnel)
  // The one event of retention does not take the second step away.
  expect(back).toMatchObject({ series: steps, dateRange: { date_from: '-14d' }, funnelsFilter: { funnelWindowInterval: 3 } })
})

test('a new insight starts with the usual event of the project', () => {
  expect(defaultQuery('TrendsQuery', '$screen').series).toEqual([{ kind: 'EventsNode', event: '$screen', name: '$screen' }])
  expect(defaultQuery('TrendsQuery', null).series).toEqual([{ kind: 'EventsNode', event: null, name: 'All events' }])
  expect(defaultQuery('PathsQuery', null).pathsFilter?.includeEventTypes).toEqual(['custom_event'])
  expect(newQuery('LifecycleQuery', true).filterTestAccounts).toBe(true)
  expect(newQuery('LifecycleQuery', false)).not.toHaveProperty('filterTestAccounts')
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
  // A formula of one series has the people of that series.
  expect(trendActors({ ...trends, trendsFilter: { formulaNodes: [{ formula: 'A+A' }, { formula: 'B * 2' }] } }, point)?.source).toMatchObject({ series: 1 })

  const funnel = defaultQuery('FunnelsQuery')
  const step = { step: 1, breakdown_value: undefined, compare_label: 'current' as const, count: 5 }
  expect(funnelActors.step(funnel, { ...step, converted: true }).source).toEqual({ kind: 'FunnelsActorsQuery', source: funnel, funnelStep: 2 })
  expect(funnelActors.step(funnel, { ...step, converted: false }).source).toMatchObject({ funnelStep: -2 })

  // The third row is the first period of the second value.
  const values = [{ label: 'Day 0', count: 4 }, { label: 'Day 1', count: 3 }]
  const row = (breakdown_value: string) => ({ date: '2026-12-01T00:00:00Z', label: 'Day 0', values, breakdown_value })
  const rows = [row('Mobile'), row('Mobile'), row('Desktop')]
  const actors = retentionActors(rows)(defaultQuery('RetentionQuery'), { result: rows[2]!, cohort: 2, period: 1, count: 3 })
  expect(actors.title).toBe('Started on 2026-12-01 · Desktop')
  expect(actors.source).toMatchObject({ interval: 0, breakdown: 'Desktop' })
  expect(actors).toMatchObject({ periods: values, period: 1 })

  const link = { source: '1_/', target: '2_/pricing', value: 3, average_conversion_time: 1 }
  const paths = pathActors(defaultQuery('PathsQuery'), { kind: 'link', link })
  expect(paths.title).toBe('/ → /pricing')
  expect(paths.source).toMatchObject({ source: { pathsFilter: { pathStartKey: '1_/', pathEndKey: '2_/pricing', stepLimit: 5 } } })
})

test('the ways of the people of a funnel step', () => {
  const step: SeriesNode = { kind: 'EventsNode', event: 'order placed' }
  const funnel: InsightQuery = { ...defaultQuery('FunnelsQuery'), series: [step, { ...step, optionalInFunnel: true } as SeriesNode, step] }
  const around = (place: number) =>
    pathsAround(funnel, place).map(({ query }) => {
      const { funnelPathType, funnelStep, funnelSource } = query.funnelPathsFilter!
      expect(funnelSource).toEqual(funnel)
      return `${funnelPathType?.replace('funnel_path_', '')} ${funnelStep}`
    })
  // Nothing leads to the first step.
  expect(around(1)).toEqual(['after_step 1'])
  expect(around(3)).toEqual(['before_step 3', 'between_steps 3', 'after_step 3'])
  expect(around(-3)).toEqual(['before_step -3', 'after_step -3'])
  // Nobody knows when an optional step was.
  expect(around(2)).toEqual([])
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
  const retention = defaultQuery('RetentionQuery')
  const between = pathsAround(steps, 2)[1]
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
    funnel_of_values: { ...steps, funnelsFilter: { funnelVizType: 'steps', funnelAggregateByHogQL: 'distinct_id' } },
    funnel_optional: { ...steps, series: [steps.series![0]!, { ...steps.series![1]!, optionalInFunnel: true } as SeriesNode, { kind: 'EventsNode', event: null }] } satisfies InsightQuery,
    retention,
    retention_cumulative: {
      ...retention,
      retentionFilter: { ...retention.retentionFilter, cumulative: true, minimumOccurrences: 2, retentionCustomBrackets: [1, 3, 7] },
    },
    retention_rolling: { ...retention, retentionFilter: { ...retention.retentionFilter, timeWindowMode: '24_hour_windows' } },
    retention_sum: {
      ...retention,
      retentionFilter: { ...retention.retentionFilter, aggregationType: 'sum', aggregationProperty: 'amount', aggregationPropertyType: 'event' },
    },
    paths: defaultQuery('PathsQuery'),
    paths_clean: { ...defaultQuery('PathsQuery'), pathsFilter: { ...defaultQuery('PathsQuery').pathsFilter, pathReplacements: true, stripQueryString: true } },
    paths_between: between!.query,
    stickiness: defaultQuery('StickinessQuery'),
    lifecycle: defaultQuery('LifecycleQuery'),
  }
  const sent = Object.fromEntries(Object.entries(queries).map(([name, query]) => [name, runnable(query)]))
  expect(sent).toEqual(serverQueries)
})
