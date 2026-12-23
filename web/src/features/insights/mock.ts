import type { QueryNode } from '@/api/query'
import { boxes, byBrowser, countries, days, funnel, lifecycle, paths, retention, stickiness, trend, week } from '@/charts/gallery/data'
import { entityName, type SeriesNode } from '@/components/series/series'
import { cursorPage, fail, type MockFeature, page } from '@/testing/mock'
import { answerQueries, type MockAnswer } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { HistoryEntry, Insight } from './api'
import type { Correlations, Found } from './correlation'
import { defaultQuery, displayOf, type InsightQuery, isTotal, typeOf } from './query'

const ROBIN = { id: 1, first_name: 'Robin Example', email: 'robin@example.com' }

export function makeInsight(id: number, name: string, query: QueryNode, more: Partial<Insight> = {}): Insight {
  return {
    id,
    short_id: `insight${id}`,
    name,
    description: '',
    query,
    favorited: false,
    saved: true,
    deleted: false,
    tags: [],
    created_at: '2026-11-02T09:00:00Z',
    created_by: ROBIN,
    last_modified_at: `2026-12-${String(Math.max(20 - id, 1)).padStart(2, '0')}T09:00:00Z`,
    last_modified_by: ROBIN,
    last_viewed_at: null,
    dashboards: [],
    ...more,
  }
}

const viz = (source: QueryNode): QueryNode => ({ kind: 'InsightVizNode', source })

/** Tests can look at this and change it: `insights(world).items`. */
export const insights = mockState(() => ({
  items: [
    makeInsight(1, 'Visits per day', viz(defaultQuery('TrendsQuery')), {
      favorited: true,
      tags: ['marketing'],
      description: 'All page views of the shop.',
    }),
    makeInsight(
      2,
      'From visit to order',
      viz({
        ...defaultQuery('FunnelsQuery'),
        series: [
          { kind: 'EventsNode', event: 'product viewed' },
          { kind: 'EventsNode', event: 'added to cart' },
          { kind: 'EventsNode', event: 'order placed' },
        ],
      }),
      { tags: ['shop'] },
    ),
    makeInsight(3, 'Who comes back', viz(defaultQuery('RetentionQuery'))),
    makeInsight(4, 'Ways through the shop', viz(defaultQuery('PathsQuery'))),
    makeInsight(5, '', viz(defaultQuery('StickinessQuery'))),
    makeInsight(6, 'New and lost people', viz(defaultQuery('LifecycleQuery'))),
    makeInsight(7, 'Largest orders', {
      kind: 'DataVisualizationNode',
      source: { kind: 'HogQLQuery', query: 'select event, count() from events group by event' },
    }),
  ],
  history: [] as (HistoryEntry & { item: number })[],
}))

function trends(query: InsightQuery): MockAnswer {
  const display = displayOf(query)
  const periods = days(30, '2026-11-23')
  if (display === 'WorldMap') return { results: countries }
  if (display === 'BoxPlot') {
    if (query.series?.some((node) => !('math_property' in node) || !node.math_property)) {
      throw fail(400, 'invalid_input', 'A numeric property must be selected for box plot.', 'query')
    }
    return { results: (query.series ?? []).flatMap((node, index) => boxes(entityName(node), index, periods)) }
  }
  if (display === 'CalendarHeatmap') {
    return { results: [{ label: '$pageview', data: [], days: [], count: week.allAggregations, aggregated_value: week.allAggregations, calendar_heatmap_data: week }] }
  }
  const compared = query.compareFilter?.compare === true
  const broken = Object.keys(query.breakdownFilter ?? {}).length > 0
  const own = broken
    ? byBrowser(4, periods)
    : (query.series ?? []).map((node: SeriesNode, order) =>
        trend(entityName(node), order + 1, periods, 1000 / (order + 1), {
          order,
          ...(node.custom_name && { custom_name: node.custom_name }),
          ...(compared && { compare_label: 'current' }),
        }),
      )
  const before = compared && !broken
    ? own.map((result) => ({ ...trend(result.label, 9, periods, 800, { order: result.order ?? 0 }), compare_label: 'previous' as const }))
    : []
  const results = [...own, ...before]
  // A total has no days.
  return { results: isTotal(display) ? results.map((result) => ({ ...result, data: [], days: [] })) : results }
}

function funnels({ series = [], funnelsFilter = {} }: InsightQuery): MockAnswer {
  if (funnelsFilter.funnelVizType === 'trends') {
    const periods = days(14, '2026-12-09')
    return { results: [{ ...trend('', 3, periods), data: periods.map((_, index) => 30 + index), label: undefined }] }
  }
  if (funnelsFilter.funnelVizType === 'time_to_convert') {
    const bins = [420, 310, 160, 90, 40, 12].map((count, index) => [index * 600, count])
    return { results: { bins, average_conversion_time: 940, median_conversion_time: 610 } }
  }
  const counts = [1200, 760, 310, 180, 90]
  return { results: funnel(counts.slice(0, series.length)).map((step, index) => ({ ...step, name: series[index] ? entityName(series[index]) : '' })) }
}

const PEOPLE = ['ada@example.com', 'grace@example.com', 'alan@example.com']
const people: MockAnswer = {
  columns: ['actor'],
  results: PEOPLE.map((email, index) => [{ id: `0195cccc-0000-7000-8000-00000000000${index}`, distinct_ids: [`user-${index + 1}`], properties: { email } }]),
}

export const mock: MockFeature = (world) => {
  const state = insights(world)
  const answer = (from: (query: InsightQuery) => MockAnswer) => (query: QueryNode) => from(query as InsightQuery)
  answerQueries(world, 'insights', {
    TrendsQuery: answer(trends),
    FunnelsQuery: answer(funnels),
    RetentionQuery: () => ({ results: retention(8) }),
    PathsQuery: () => ({ results: paths }),
    StickinessQuery: answer(({ series = [] }) => ({ results: series.map((node, order) => stickiness(entityName(node), order)) })),
    LifecycleQuery: () => ({ results: lifecycle(days(30, '2026-11-23')) }),
    HogQLQuery: ({ query }) =>
      String(query).includes('count() from events group by event')
        ? { columns: ['event', 'count()'], results: [['$pageview', 4210], ['order placed', 88]] }
        : undefined,
    FunnelCorrelationQuery: ({ funnelCorrelationType, funnelCorrelationExcludeEventNames: without }) => {
      const row = (name: string, success_count: number, failure_count: number, odds_ratio: number, value?: string): Found => ({
        name,
        ...(value !== undefined && { value }),
        success_count,
        failure_count,
        odds_ratio,
        correlation_type: odds_ratio > 1 ? 'success' : 'failure',
      })
      const events =
        funnelCorrelationType === 'properties'
          ? [row('$browser', 210, 190, 3.61, 'Firefox'), row('$browser', 0, 88, 0.02, '')]
          : [row('payment failed', 12, 260, 0.13), row('help opened', 240, 160, 5.2)].filter(({ name }) => !(without as string[]).includes(name))
      return { results: { events, success_total: 310, failure_total: 890, skewed: false, too_many_values: [] } satisfies Correlations }
    },
    ActorsQuery: ({ source }) =>
      ['InsightActorsQuery', 'FunnelsActorsQuery', 'FunnelCorrelationActorsQuery'].includes((source as QueryNode | undefined)?.kind ?? '') ? people : undefined,
  })

  const find = (id: string | undefined, deletedToo = false) => {
    const found = state.items.find((item) => (item.short_id === id || String(item.id) === id) && (deletedToo || !item.deleted))
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const log = (item: Insight, activity: string, fields: string[]) =>
    state.history.unshift({
      id: String(state.history.length + 1),
      item: item.id,
      user: ROBIN,
      activity,
      detail: { name: item.name, changes: fields.map((field) => ({ field })) },
      created_at: new Date().toISOString(),
    })
  return {
    'GET /api/projects/:team/insights/': (request) => {
      const { query } = request
      const search = (query.get('search') ?? '').toLowerCase()
      const tags = JSON.parse(query.get('tags') ?? '[]') as string[]
      const order = query.get('order') ?? '-last_modified_at'
      const key = order.replace(/^-/, '') as 'name' | 'last_modified_at'
      const found = state.items
        .filter((item) => !item.deleted)
        .filter(({ name, description }) => `${name} ${description}`.toLowerCase().includes(search))
        .filter((item) => !query.get('insight') || typeOf(item.query) === query.get('insight'))
        .filter(({ favorited }) => !query.get('favorited') || favorited)
        .filter((item) => tags.length === 0 || item.tags.some((tag) => tags.includes(tag)))
        .toSorted((a, b) => String(a[key]).localeCompare(String(b[key])) * (order.startsWith('-') ? -1 : 1))
      return cursorPage(request, found, Number(query.get('limit') ?? 100))
    },
    'POST /api/projects/:team/insights/': ({ body }) => {
      if (typeof body.name === 'string' && body.name.length > 400) throw fail(400, 'invalid_input', 'This is too long.', 'name')
      const item = makeInsight(Math.max(...state.items.map(({ id }) => id)) + 1, '', body.query as QueryNode, { ...(body as Partial<Insight>), last_modified_at: new Date().toISOString() })
      state.items.push(item)
      log(item, 'created', [])
      return Response.json(item, { status: 201 })
    },
    'POST /api/projects/:team/insights/viewed/': () => new Response(null, { status: 201 }),
    'GET /api/projects/:team/insights/:id/activity/': ({ params }) => {
      const { id } = find(params.id)
      return page(state.history.filter(({ item }) => item === id))
    },
    'GET /api/projects/:team/insights/:id/': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/insights/:id/': ({ params, body }) => {
      const item = find(params.id, body.deleted === false)
      Object.assign(item, body)
      log(item, body.deleted === undefined ? 'updated' : body.deleted ? 'deleted' : 'restored', Object.keys(body))
      return item
    },
  }
}

