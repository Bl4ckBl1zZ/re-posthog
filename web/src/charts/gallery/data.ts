import type {
  BoxPlotResult,
  FunnelStep,
  LifecycleResult,
  PathsLink,
  RetentionResult,
  StickinessResult,
  TrendResult,
  WeekResult,
} from '../types'

/** The same numbers on every run. */
export function random(seed: number): () => number {
  let state = seed
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0
    return state / 2 ** 32
  }
}

export function days(count: number, start = '2026-10-01', step = 1): string[] {
  const first = Date.parse(start)
  return Array.from({ length: count }, (_, i) => new Date(first + i * step * 86400_000).toISOString().slice(0, 10))
}

export function trend(label: string, seed: number, periods: string[], level = 1000, extra: Partial<TrendResult> = {}): TrendResult {
  const next = random(seed * 7919 + 17)
  const phase = next() * 6
  const data = periods.map((_, i) =>
    Math.round(level * (1 + 0.3 * Math.sin(i / 9 + phase) + 0.12 * Math.sin((i / 7) * 2 * Math.PI) + 0.15 * next())),
  )
  const count = data.reduce((sum, value) => sum + value, 0)
  return { label, data, days: periods, count, aggregated_value: count, order: 0, ...extra }
}

export const BROWSERS = ['Chrome', 'Safari', 'Firefox', 'Edge', 'Samsung Internet', 'Opera', 'Brave', 'Arc', 'Vivaldi', 'DuckDuckGo']

export function byBrowser(count: number, periods: string[]): TrendResult[] {
  return Array.from({ length: count }, (_, i) =>
    trend('Pageview', i + 1, periods, 4000 / (i + 1.5), { breakdown_value: BROWSERS[i] ?? `Browser ${i + 1}` }),
  )
}

export const COUNTRY_VALUES: [string, number][] = [
  ['US', 48210], ['DE', 21340], ['GB', 18422], ['FR', 12030], ['IN', 11876], ['BR', 9821], ['CA', 8100], ['NL', 7420],
  ['AU', 5210], ['ES', 4980], ['PL', 4120], ['SE', 3890], ['JP', 3602], ['IT', 3401], ['MX', 2210], ['CH', 2100],
  ['SG', 1920], ['AT', 1804], ['NG', 1203], ['ZA', 980], ['KR', 912], ['TR', 804], ['AR', 640], ['ID', 610], ['EG', 402],
  ['CL', 310], ['NZ', 280], ['MT', 95], ['KE', 88], ['IS', 41], ['MN', 7],
]

export const countries: TrendResult[] = [...COUNTRY_VALUES, [null, 512] as const].map(([code, value]) => ({
  label: 'Pageview',
  data: [],
  days: [],
  count: value,
  aggregated_value: value,
  breakdown_value: code,
}))

export function funnel(counts: number[], breakdown_value?: string): FunnelStep[] {
  const names = ['Visited landing page', 'Signed up', 'Created a project', 'Sent first event', 'Invited a colleague']
  return counts.map((count, order) => ({
    name: names[order] ?? `Step ${order + 1}`,
    order,
    count,
    average_conversion_time: order ? 340 * order * order : null,
    median_conversion_time: order ? 95 * order : null,
    ...(breakdown_value === undefined ? {} : { breakdown_value }),
  }))
}

export function retention(cohorts: number, breakdown_value?: string): RetentionResult[] {
  return days(cohorts, '2026-12-01').map((date, row) => {
    const next = random(row + 5)
    const size = Math.round(800 + next() * 500)
    return {
      date: `${date}T00:00:00+01:00`,
      label: `Day ${row}`,
      values: Array.from({ length: cohorts }, (_, i) => ({
        count: i + row >= cohorts ? 0 : i === 0 ? size : Math.round(size * ((breakdown_value === 'Mobile' ? 0.28 : 0.42) / Math.sqrt(i) + 0.05 * next())),
      })),
      ...(breakdown_value === undefined ? {} : { breakdown_value }),
    }
  })
}

const link = (source: string, target: string, value: number): PathsLink => ({
  source,
  target,
  value,
  average_conversion_time: 4000 + value * 11,
})

export const paths: PathsLink[] = [
  link('1_/', '2_/pricing', 420),
  link('1_/', '2_/docs/getting-started/installation', 310),
  link('1_/', '2_/signup', 180),
  link('1_/blog/how-we-made-our-queries-ten-times-faster', '2_/', 140),
  link('1_/blog/how-we-made-our-queries-ten-times-faster', '2_/pricing', 60),
  link('1_/docs', '2_/docs/getting-started/installation', 210),
  link('2_/pricing', '3_/signup', 250),
  link('2_/pricing', '3_/docs', 90),
  link('2_/docs/getting-started/installation', '3_/docs/events', 260),
  link('2_/docs/getting-started/installation', '3_/signup', 70),
  link('2_/signup', '3_/onboarding', 150),
  link('2_/', '3_/pricing', 80),
  link('3_/signup', '4_/onboarding', 270),
  link('3_/docs/events', '4_/docs/identify', 120),
  link('3_/docs/events', '4_/signup', 60),
  link('3_/onboarding', '4_/project/1/insights', 120),
  link('3_/pricing', '4_/signup', 40),
  link('4_/onboarding', '5_/project/1/insights', 200),
  link('4_/signup', '5_/onboarding', 70),
]

export function lifecycle(periods: string[]): LifecycleResult[] {
  const make = (status: LifecycleResult['status'], seed: number, level: number): LifecycleResult => {
    const base = trend(`Pageview - ${status}`, seed, periods, Math.abs(level))
    const data = level < 0 ? base.data.map((value) => (value === null ? null : -value)) : base.data
    return { ...base, data, status }
  }
  return [make('new', 1, 210), make('returning', 2, 420), make('resurrecting', 3, 90), make('dormant', 4, -240)]
}

export function stickiness(label: string, order: number, count = 14): StickinessResult {
  const next = random(order + 3)
  const data = Array.from({ length: count }, (_, i) => Math.round((1400 / (i + 1 + order)) * (0.9 + next() * 0.2)))
  return { label, order, data, days: data.map((_, i) => i + 1), count: data.reduce((sum, n) => sum + n, 0) }
}

/** The third period has no events, and the largest values are far away. */
export function boxes(label: string, series: number, periods: string[]): BoxPlotResult[] {
  const next = random(series + 41)
  return periods.map((day, index) => {
    const none = index === 2
    const p25 = none ? 0 : Math.round(20 + 15 * next() + series * 10)
    const median = none ? 0 : Math.round(p25 + 5 + 10 * next())
    const p75 = none ? 0 : Math.round(median + 6 + 14 * next())
    return {
      day,
      count: none ? 0 : Math.round(200 + 300 * next()),
      min: none ? 0 : Math.round(p25 / 2),
      p25,
      median,
      p75,
      max: none ? 0 : p75 * 5,
      mean: none ? 0 : median + 4,
      series_index: series,
      series_label: label,
    }
  })
}

/** Visits in office hours, with none at night. */
export const week: WeekResult = (() => {
  const next = random(5)
  const data = [1, 2, 3, 4, 5, 6, 7].flatMap((row) =>
    Array.from({ length: 15 }, (_, index) => ({ row, column: index + 7, value: Math.round((row < 6 ? 400 : 90) * (0.4 + next())) })),
  )
  const sum = (own: typeof data) => own.reduce((total, { value }) => total + value, 0)
  return {
    data,
    rowAggregations: [1, 2, 3, 4, 5, 6, 7].map((row) => ({ row, value: sum(data.filter((cell) => cell.row === row)) })),
    columnAggregations: Array.from({ length: 15 }, (_, index) => ({ column: index + 7, value: sum(data.filter(({ column }) => column === index + 7)) })),
    allAggregations: sum(data),
  }
})()
