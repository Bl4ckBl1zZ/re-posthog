import type { QueryNode } from '@/api/query'
import { fail, type MockFeature, page } from '@/testing/mock'
import { answerQueries, type MockAnswer, queryAnswers } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Preset } from './presets-api'

const DAY = 86_400_000
const midnight = () => Math.floor(Date.now() / DAY) * DAY
const iso = (time: number) => new Date(time).toISOString().replace('.000', '')
const day = (ago: number) => iso(midnight() - ago * DAY)

const VALUES: Record<string, unknown[]> = {
  Page: ['/', '/pricing', '/docs/<id>', '/blog/a-very-long-title-that-somebody-has-written-for-a-search-engine'],
  InitialPage: ['/', '/pricing', '/docs/<id>'],
  ExitPage: ['/pricing', '/'],
  PreviousPage: ['/', 'https://news.example.com/item'],
  InitialChannelType: ['Direct', 'Organic Search', 'Referral', 'Paid Social'],
  InitialReferringDomain: ['$direct', 'www.google.com', 'github.com'],
  DeviceType: ['Desktop', 'Mobile', null],
  Browser: ['Chrome', 'Safari', 'Firefox'],
  Country: ['US', 'DE', 'JP', null],
  City: [['DE', 'Berlin'], ['US', null]],
  Region: [['DE', 'BE', 'Berlin'], ['US', 'CA', 'California']],
  Viewport: [['1920', '1080'], ['390', '844']],
  Language: ['en-US', 'de-DE'],
  Timezone: [1, -5, 5.5],
}

const pair = (now: number, before: number, compared: boolean) => [now, compared ? before : null]

function stats({ breakdownBy, includeBounceRate, includeAvgTimeOnPage, conversionGoal, compareFilter, limit }: QueryNode): MockAnswer {
  const compared = compareFilter !== undefined
  const names =
    breakdownBy === 'FrustrationMetrics'
      ? ['rage_clicks', 'dead_clicks', 'errors']
      : conversionGoal
        ? ['visitors', 'total_conversions', 'unique_conversions', 'conversion_rate']
        : ['visitors', 'views', ...(includeAvgTimeOnPage ? ['avg_time_on_page'] : []), ...(includeBounceRate ? ['bounce_rate'] : [])]
  const values = VALUES[String(breakdownBy)] ?? ['newsletter', null]
  const rows = values.map((value, index) => {
    const size = Math.round(1840 / (index + 1))
    const numbers = names.map((name) => {
      if (name.endsWith('rate')) return pair(0.42 + index / 10, 0.4, compared)
      if (name === 'avg_time_on_page') return pair(75 - index * 8, 60, compared)
      return name === 'views' ? pair(size * 3, size * 2, compared) : pair(size, Math.round(size * 1.2), compared)
    })
    return [value, ...numbers, ...(breakdownBy === 'FrustrationMetrics' ? [] : [1 / (index + 2)])]
  })
  const fill = breakdownBy === 'FrustrationMetrics' ? [] : ['ui_fill_fraction']
  return {
    results: rows.slice(0, Number(limit)),
    columns: ['breakdown_value', ...names, ...fill].map((name) => `context.columns.${name}`),
  }
}

function overview({ compareFilter, conversionGoal }: QueryNode): MockAnswer {
  const item = (key: string, kind: string, value: number, before: number, isIncreaseBad: true | null = null) => {
    const previous = compareFilter ? before : null
    const change = previous === null ? null : Math.round((100 * (value - previous)) / previous)
    return { key, kind, isIncreaseBad, value, previous, changeFromPreviousPct: change }
  }
  return {
    results: conversionGoal
      ? [
          item('visitors', 'unit', 3120, 2800),
          item('total conversions', 'unit', 214, 190),
          item('unique conversions', 'unit', 180, 160),
          item('conversion rate', 'percentage', 5.77, 5.71),
        ]
      : [
          item('visitors', 'unit', 3120, 2800),
          item('views', 'unit', 12480, 13100),
          item('sessions', 'unit', 4210, 4100),
          item('session duration', 'duration_s', 184.4, 171),
          item('bounce rate', 'percentage', 38.25, 35, true),
        ],
  }
}

const wave = (index: number) => 400 + Math.round(90 * Math.sin(index))

interface MockSeries {
  custom_name?: string
}

function chart(query: QueryNode): MockAnswer | undefined {
  const { series, compareFilter, tags, breakdownFilter, trendsFilter } = query
  const { productKey, name } = (tags ?? {}) as { productKey?: string; name?: string }
  if (productKey !== 'web_analytics') return undefined
  if ((trendsFilter as { display?: string } | undefined)?.display === 'CalendarHeatmap') {
    const data = [1, 2, 3, 4, 5].flatMap((row) => [9, 10, 11, 14, 15, 20].map((column) => ({ row, column, value: row * 7 + column })))
    const sum = (key: 'row' | 'column', of: number) => data.filter((cell) => cell[key] === of).reduce((all, { value }) => all + value, 0)
    const week = {
      data,
      rowAggregations: [1, 2, 3, 4, 5].map((row) => ({ row, value: sum('row', row) })),
      columnAggregations: [9, 10, 11, 14, 15, 20].map((column) => ({ column, value: sum('column', column) })),
      allAggregations: data.reduce((all, { value }) => all + value, 0),
    }
    return { results: [{ label: 'Active hours', data: [], days: [], count: 0, calendar_heatmap_data: week }] }
  }
  if (name === 'top events') {
    const events = [['signed_up', 180], ['$autocapture', 96], ['$rageclick', 4]] as const
    return { results: events.map(([event, count]) => ({ label: event, breakdown_value: event, data: [], days: [], count, aggregated_value: count })) }
  }
  const line = (label: string | undefined, order: number, shift: number, more: object = {}) => {
    const isVital = name === 'vitals chart'
    const data = Array.from({ length: 8 }, (_, index) => (isVital ? 180 + index * 9 : Math.round(wave(index) / (order + 1)) - shift))
    const days = data.map((_, index) => day(7 - index + shift / 7).slice(0, 10))
    return { label, custom_name: label, data, days, count: 0, order, ...more }
  }
  if (breakdownFilter) {
    const values = ['Chrome', 'Safari', '$$_posthog_breakdown_null_$$']
    return { results: values.map((value, order) => line(value, order, 0, { breakdown_value: value })) }
  }
  // A formula makes one line of all series.
  const names = (trendsFilter as { formulaNodes?: MockSeries[] } | undefined)?.formulaNodes ?? (series as MockSeries[])
  const lines = names.flatMap(({ custom_name }, order) =>
    compareFilter
      ? [line(custom_name, order, 0, { compare_label: 'current' }), line(custom_name, order, 49, { compare_label: 'previous' })]
      : [line(custom_name, order, 0)],
  )
  return { results: lines }
}

function retention({ tags }: QueryNode): MockAnswer | undefined {
  if ((tags as { productKey?: string } | undefined)?.productKey !== 'web_analytics') return undefined
  const weeks = [3, 2, 1, 0]
  const cohort = (ago: number) => ({
    date: day(ago * 7 + new Date().getUTCDay()),
    label: `Week ${3 - ago}`,
    values: weeks.slice(0, ago + 1).map((_, week) => ({ count: Math.round(300 / (week * 3 + 1)), label: `Week ${week}` })),
  })
  return { results: weeks.map(cohort) }
}

export const presets = mockState((): Preset[] => [
  {
    id: 1,
    short_id: 'phones',
    name: 'Phones',
    description: 'People on the way',
    pinned: true,
    filters: { from: '-30d', device: 'Mobile' },
    last_modified_at: '2026-12-01T10:00:00Z',
  },
])

/** Page views of the last minutes, the newest first. */
function liveRows() {
  const paths = ['/', '/pricing', '/docs/42']
  const referrers = ['$direct', 'www.google.com']
  const browsers = ['Chrome', 'Safari', 'Firefox']
  return Array.from({ length: 40 }, (_, index) => [
    `0197c5a0-0000-7000-8000-0000000001${String(index).padStart(2, '0')}`,
    iso(Date.now() - 5000 - index * 40_000),
    `visitor-${index % 12}`,
    paths[index % 3],
    referrers[index % 2],
    index % 4 === 3 ? 'Mobile' : 'Desktop',
    browsers[index % 3],
    index % 5 === 0 ? null : index % 2 === 0 ? 'DE' : 'US',
  ])
}

/** By the name that `hogql` in `api.ts` gives them. */
const HOGQL: Record<string, () => unknown[]> = {
  online: () => [[17]],
  vitals: () => [[180, 2900, 1500, 0.31]],
  sessions: () => {
    const session = (index: number, ...values: unknown[]) => {
      const start = midnight() - index * 5_400_000
      const id = `0197c5a0-0000-7000-8000-00000000000${index}`
      return [id, iso(start), iso(start + 95_000), ...values, `0000000${index}-0000-4000-8000-000000000000`]
    }
    return [
      session(1, 95, 4, 'https://example.com/pricing', 'https://example.com/signup', 'Organic Search', false),
      session(2, 0, 1, 'https://example.com/blog/a-very-long-title-that-somebody-has-written', 'https://example.com/', 'Direct', true),
    ]
  },
  'session persons': () => [['00000001-0000-4000-8000-000000000000', 'ann@example.com']],
  'live views': liveRows,
  hosts: () => [['example.com', 900], ['shop.example.com', 120]],
  // Everything is there, only not how far people scroll.
  health: () => [[12480, 9000, 0, 0, 1500, 12480]],
  'top pages': () => [['example.com', '/', 4000], ['example.com', '/pricing', 1200], ['example.com', '/docs/42', 90], ['example.com', '/docs/43', 30]],
}

export const mock: MockFeature = (world) => {
  // The mock of insights answers every query of these kinds, and two answers are a fault. So these come before it, unless a
  // test has its own.
  const { kinds } = queryAnswers(world)
  kinds.TrendsQuery ??= chart
  kinds.RetentionQuery ??= retention
  answerQueries(world, 'web-analytics', {
    WebOverviewQuery: overview,
    WebStatsTableQuery: stats,
    WebExternalClicksTableQuery: () => ({
      results: [['https://github.com/example/repo', [52, 40], [61, 44]]],
      columns: ['context.columns.url', 'context.columns.visitors', 'context.columns.clicks'],
    }),
    WebGoalsQuery: () => ({
      results: [
        ['Signed up', [180, 160], [214, 190], [0.0577, 0.0571]],
        ['Checkout started', [90, null], [120, null], [0.029, null]],
      ],
    }),
    WebVitalsPathBreakdownQuery: () => ({
      results: [
        {
          good: [{ path: '/', value: 120, count: 900 }],
          needs_improvements: [{ path: '/pricing', value: 320, count: 410 }],
          poor: [],
        },
      ],
    }),
    SessionAttributionExplorerQuery: ({ groupBy }) => {
      const channel = (name: string) => ((groupBy as string[]).includes('ChannelType') ? name : [name])
      return {
        results: [
          [2100, channel('Direct'), ['$direct'], [], [], [], [], ['https://example.com/']],
          [940, channel('Organic Search'), ['www.google.com', 'duckduckgo.com'], ['news'], [], [], ['gclid'], ['https://example.com/pricing']],
        ],
      }
    },
    HogQLQuery: ({ tags }) => {
      const { productKey, name } = (tags ?? {}) as { productKey?: string; name?: string }
      const answer = productKey === 'web_analytics' && name ? HOGQL[name] : undefined
      return answer && { results: answer() }
    },
  })
  const list = presets(world)
  const find = (id: string | undefined) => {
    const preset = list.find(({ short_id }) => short_id === id)
    if (!preset) throw fail(404, 'not_found', 'Not found.')
    return preset
  }
  return {
    'GET /api/projects/:team/web_analytics_filter_presets/': () => page(list),
    'POST /api/projects/:team/web_analytics_filter_presets/': ({ body }) => {
      const id = list.length + 1
      const preset: Preset = { description: '', pinned: false, filters: {}, ...(body as { name: string }), id, short_id: `preset${id}`, last_modified_at: new Date().toISOString() }
      list.unshift(preset)
      return preset
    },
    'PATCH /api/projects/:team/web_analytics_filter_presets/:id/': ({ params, body }) => Object.assign(find(params.id), body),
    'DELETE /api/projects/:team/web_analytics_filter_presets/:id/': ({ params }) => {
      list.splice(list.indexOf(find(params.id)), 1)
    },
  }
}
