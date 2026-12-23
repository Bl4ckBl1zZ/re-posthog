import type { QueryNode } from '@/api/query'
import type { MockFeature } from '@/testing/mock'
import { answerQueries, type MockAnswer } from '@/testing/query'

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

function chart({ series, compareFilter, tags }: QueryNode): MockAnswer | undefined {
  const { productKey, name } = (tags ?? {}) as { productKey?: string; name?: string }
  if (productKey !== 'web_analytics') return undefined
  const [first] = series as { custom_name: string }[]
  const line = (shift: number, compare_label?: string) => {
    const data = Array.from({ length: 8 }, (_, index) => (name === 'chart' ? wave(index) - shift : 180 + index * 9))
    const days = data.map((_, index) => day(7 - index + shift / 7).slice(0, 10))
    return { label: first?.custom_name, custom_name: first?.custom_name, data, days, count: 0, order: 0, ...(compare_label && { compare_label }) }
  }
  return { results: compareFilter ? [line(0, 'current'), line(49, 'previous')] : [line(0)] }
}

/** By the name that `hogql` in `api.ts` gives them. */
const HOGQL: Record<string, () => unknown[]> = {
  online: () => [[17]],
  hours: () => [1, 2, 3, 4, 5].flatMap((weekday) => [9, 10, 11, 14, 15, 20].map((hour) => [weekday, hour, weekday * 7 + hour])),
  vitals: () => [[180, 2900, 0.31, 1500]],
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
  'live minutes': () => {
    const now = Math.floor(Date.now() / 60_000) * 60_000
    return Array.from({ length: 25 }, (_, i) => [iso(now - i * 60_000), 3 + (i % 5), 9 + (i % 7)])
  },
  'live Pages': () => [['/', 9], ['/pricing', 4]],
  'live Referrers': () => [['$direct', 8], ['www.google.com', 5]],
  'live Countries': () => [['DE', 7], ['US', 6], [null, 1]],
  'live Devices': () => [['Desktop', 10], ['Mobile', 4]],
}

export const mock: MockFeature = (world) => {
  answerQueries(world, 'web-analytics', {
    TrendsQuery: chart,
    RetentionQuery: ({ tags }) => {
      if ((tags as { productKey?: string } | undefined)?.productKey !== 'web_analytics') return undefined
      const weeks = [3, 2, 1, 0]
      const cohort = (ago: number) => ({
        date: day(ago * 7 + new Date().getUTCDay()),
        label: `Week ${3 - ago}`,
        values: weeks.slice(0, ago + 1).map((_, week) => ({ count: Math.round(300 / (week * 3 + 1)), label: `Week ${week}` })),
      })
      return { results: weeks.map(cohort) }
    },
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
  return {}
}
