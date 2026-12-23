/** PostHog's result shapes, with values worked out by hand. */
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import type { ReactElement } from 'react'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import {
  BarChart,
  BREAKDOWN_OTHER,
  FunnelChart,
  FunnelTrendChart,
  LifecycleChart,
  PieChart,
  RetentionCurves,
  RetentionTable,
  seriesKey,
  Sparkline,
  StickinessChart,
  TimeSeriesChart,
  TimeToConvertChart,
  WorldMap,
  type FunnelStep,
  type RetentionResult,
  type TrendResult,
} from '.'
import { ChartCaution } from './core/caution'
import { toCsv, cell } from './core/csv'
import { formatTicks, formatValue } from './core/format'
import { truncate } from './core/measure'
import { xmlSafe } from './core/png'
import { bucketTitle, parseBuckets } from './core/time'
import { readFunnel } from './funnel'
import { meanRetention, readRetention } from './retention'
import { layoutSeries, type ChartSeries } from './series/layout'
import { seriesLabels, toSeries } from './series/trends'
import { COUNTRIES } from './world/countries'

let onScreen: (() => void)[] = []
beforeEach(() => {
  onScreen = []
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback: (entries: { isIntersecting: boolean }[]) => void) {
        onScreen.push(() => callback([{ isIntersecting: true }]))
      }
      observe() {}
      disconnect() {}
    },
  )
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(800)
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

function show(chart: ReactElement) {
  const result = render(chart)
  act(() => onScreen.forEach((run) => run()))
  return result
}
/** The table view, row by row. */
function table(chart: ReactElement): string[][] {
  show(chart)
  fireEvent.click(screen.getByRole('button', { name: 'Table' }))
  return screen
    .getAllByRole('row')
    .map((row) => [...row.querySelectorAll('th,td')].map((one) => one.textContent ?? ''))
}
/** What the CSV button saves. */
async function csv(chart: ReactElement): Promise<string> {
  const saved: Blob[] = []
  vi.spyOn(URL, 'createObjectURL').mockImplementation((blob) => {
    saved.push(blob as Blob)
    return 'blob:x'
  })
  vi.spyOn(HTMLAnchorElement.prototype, 'click').mockReturnValue(undefined)
  show(chart)
  fireEvent.click(screen.getByRole('button', { name: 'Download as CSV' }))
  return (await saved[0]!.text()).replace('\ufeff', '')
}

const time = { timezone: 'UTC', computedAt: '2026-12-22T11:00:00Z', interval: 'day' } as const
const step = (order: number, count: number, extra: Partial<FunnelStep> = {}): FunnelStep => ({
  name: `Step ${order + 1}`,
  order,
  count,
  average_conversion_time: null,
  median_conversion_time: null,
  ...extra,
})
const trend = (label: string, data: (number | null)[], extra: Partial<TrendResult> = {}): TrendResult => ({
  label,
  data,
  days: data.map((_, i) => `2026-12-${String(23 - data.length + i).padStart(2, '0')}`),
  count: data.reduce<number>((sum, value) => sum + (value ?? 0), 0),
  order: 0,
  ...extra,
})

describe('1. funnels with a previous period', () => {
  const flat = [
    step(0, 100, { compare_label: 'current' }),
    step(1, 40, { compare_label: 'current' }),
    step(0, 200, { compare_label: 'previous' }),
    step(1, 50, { compare_label: 'previous' }),
  ]
  test('a flat list holds two funnels', () => {
    const { names, groups } = readFunnel(flat)
    expect(names).toEqual(['Step 1', 'Step 2'])
    expect(groups.map(({ previous, slot, steps }) => [previous, slot, steps.map(({ count }) => count), steps[1]!.fromFirst])).toEqual([
      [false, 0, [100, 40], 0.4],
      [true, 0, [200, 50], 0.25],
    ])
  })
  test('with a breakdown the periods of a value stand together', () => {
    const list = (value: string, compare_label: 'current' | 'previous', counts: number[]) =>
      counts.map((count, order) => step(order, count, { breakdown_value: [value], breakdown: [value], compare_label }))
    const { groups } = readFunnel([
      list('Chrome', 'current', [10, 5]),
      list('Safari', 'current', [8, 2]),
      list('Chrome', 'previous', [20, 4]),
      list('Safari', 'previous', [0, 0]),
    ])
    expect(groups.map(({ label, previous, slot }) => [label, previous, slot])).toEqual([
      ['Chrome', false, 0],
      ['Chrome', true, 0],
      ['Safari', false, 1],
      ['Safari', true, 1],
    ])
  })
  test('table and picked point tell the period', () => {
    const rows = table(<FunnelChart title="x" results={flat} />)
    expect(rows[0]!.slice(0, 4)).toEqual(['Step', 'Period', 'Reached', 'From first step'])
    expect(rows.slice(1).map((row) => row.slice(0, 4))).toEqual([
      ['1. Step 1', 'Current', '100', '100%'],
      ['1. Step 1', 'Previous', '200', '100%'],
      ['2. Step 2', 'Current', '40', '40%'],
      ['2. Step 2', 'Previous', '50', '25%'],
    ])
  })
  test('the text under a step does not add the periods up', () => {
    show(<FunnelChart title="x" results={flat} />)
    expect(screen.getByText('40% · 40')).toBeTruthy()
    expect(screen.getByText('Previous 25% · 50')).toBeTruthy()
  })
  test('time to convert has two results', () => {
    const bins = (a: number, b: number): [number, number][] => [[0, a], [60, b]]
    const rows = table(
      <TimeToConvertChart
        title="x"
        results={[
          { bins: bins(3, 1), average_conversion_time: 40, median_conversion_time: 30, compare_label: 'current' },
          { bins: bins(2, 8), average_conversion_time: 70, median_conversion_time: 65, compare_label: 'previous' },
        ]}
      />,
    )
    expect(rows[0]).toEqual([
      'Time to convert', 'From (seconds)', 'To (seconds)', 'Converted', 'Share', 'Converted (previous)', 'Share (previous)',
    ])
    expect(rows[1]!.slice(3)).toEqual(['3', '75%', '2', '20%'])
    expect(rows[2]!.slice(3)).toEqual(['1', '25%', '8', '80%'])
  })
  test('cohorts show their name', () => {
    const { groups } = readFunnel([[step(0, 5, { breakdown_value: 12, breakdown: 'Power users' })]])
    expect(groups[0]!.label).toBe('Power users')
  })
})

describe('2. stickiness', () => {
  const result = { label: '$pageview', order: 0, count: 100, data: [100, 50, 25], days: [1, 2, 3] }
  const labels = ['1 day or more', '2 days or more', '3 days or more']
  test('percentages are of count, and cumulative data is not added up again', () => {
    const rows = table(<StickinessChart title="x" interval="day" cumulative results={[{ ...result, labels }]} />)
    expect(rows.slice(1)).toEqual([
      ['1 day or more', '100%'],
      ['2 days or more', '50%'],
      ['3 days or more', '25%'],
    ])
  })
  test('without labels the mode decides the words', () => {
    const rows = table(<StickinessChart title="x" interval="day" unit="count" cumulative results={[result]} />)
    expect(rows.slice(1)).toEqual([['1 day or more', '100'], ['2 days or more', '50'], ['3 days or more', '25']])
  })
})

const cohort = (day: string, counts: number[], extra: Partial<RetentionResult> = {}, amounts?: number[]): RetentionResult => ({
  date: `2026-12-${day}T00:00:00Z`,
  label: 'Day',
  values: counts.map((count, i) => ({ count, ...(amounts ? { aggregation_value: amounts[i]! } : {}) })),
  breakdown_value: null,
  ...extra,
})
const read = (results: RetentionResult[], reference: 'total' | 'previous' = 'total') =>
  readRetention(results, 'day', reference, { timezone: 'UTC', computedAt: '2026-12-22T11:00:00Z' })

describe('3. mean retention', () => {
  // 50% of 100 and 10% of 300, and an empty cohort that does not count.
  const results = [cohort('01', [100, 50]), cohort('02', [300, 30]), cohort('03', [0, 0])]
  test('simple is the default: (50 + 10) / 2', () => {
    expect(meanRetention(read(results))).toEqual([100, 30])
    expect(meanRetention(read(results), 'simple')).toEqual([100, 30])
  })
  test('weighted by cohort size: (50 x 100 + 10 x 300) / 400', () => {
    expect(meanRetention(read(results), 'weighted')).toEqual([100, 20])
  })
  test('amounts: (8 + 4) / 2, and (8 x 100 + 4 x 300) / 400', () => {
    const amounts = [cohort('01', [100, 50], {}, [20, 8]), cohort('02', [300, 30], {}, [10, 4]), cohort('03', [0, 0], {}, [0, 0])]
    expect(meanRetention(read(amounts))).toEqual([15, 6])
    expect(meanRetention(read(amounts), 'weighted')).toEqual([12.5, 5])
  })
  test('compared with the period before, weights stay the cohort sizes', () => {
    // 20 of 40 is 50%, 30 of 30 is 100%: (50 x 100 + 100 x 300) / 400.
    const chain = [cohort('01', [100, 40, 20]), cohort('02', [300, 30, 30])]
    expect(meanRetention(read(chain, 'previous'), 'weighted')[2]).toBeCloseTo(87.5)
    expect(meanRetention(read(chain, 'previous'))[2]).toBeCloseTo(75)
  })
  test('the prop reaches table and curves', () => {
    show(<RetentionTable {...time} title="x" results={results} mean="weighted" />)
    expect(screen.getAllByRole('row')[1]!.textContent).toContain('20.0%')
    cleanup()
    onScreen = []
    const rows = table(<RetentionCurves {...time} title="x" results={results} show="average" mean="weighted" />)
    expect(rows[2]).toEqual(['Day 1', '20%'])
  })
})

test('4. null on every cohort is no breakdown', () => {
  expect(read([cohort('01', [1, 1])]).groups).toEqual([])
  show(<RetentionTable {...time} title="x" results={[cohort('01', [4, 1])]} />)
  expect(screen.queryByText(/None/)).toBeNull()
  // Next to other values it is one of them.
  const both = [cohort('01', [1, 1]), cohort('01', [1, 1], { breakdown_value: 'Chrome' })]
  expect(read(both).groups.map(({ label }) => label)).toEqual(['None', 'Chrome'])
})

test('5. custom brackets give headings and end dates', () => {
  const labels = ['Day 0', 'Day 1-3', 'Day 4-10', 'Day 11-30']
  const values = [9, 8, 7, 6].map((count, i) => ({ count, label: labels[i]! }))
  // Day 1-3 of December 12 ends with the 15th, day 4-10 with the 22nd, which is today.
  const { periods, cohorts } = read([cohort('12', [], { values }), cohort('19', [], { values })])
  expect(periods).toEqual(labels)
  expect(cohorts[0]!.incompleteFrom).toBe(2)
  expect(cohorts[0]!.counts).toEqual([9, 8, 7, null])
  // Day 1-3 of the 19th is the 20th to the 22nd.
  expect(cohorts[1]!.incompleteFrom).toBe(1)
  expect(cohorts[1]!.counts).toEqual([9, 8, null, null])
})

describe('6. names', () => {
  const two = [
    trend('$pageview - Chrome', [1], { breakdown_value: 'Chrome' }),
    trend(`$pageview - ${BREAKDOWN_OTHER}`, [1], { breakdown_value: BREAKDOWN_OTHER }),
    trend('sign up - Chrome', [1], { breakdown_value: ['Chrome'], order: 1, custom_name: 'Registered' }),
    trend(`sign up - ${BREAKDOWN_OTHER}`, [1], { breakdown_value: BREAKDOWN_OTHER, order: 1, custom_name: 'Registered' }),
  ]
  test('several series with a breakdown', () => {
    expect(seriesLabels(two)).toEqual(['$pageview · Chrome', '$pageview · Other', 'Registered · Chrome', 'Registered · Other'])
  })
  test('one series, two breakdowns, a cohort, a custom name', () => {
    expect(seriesLabels([trend('Chrome', [1], { breakdown_value: 'Chrome' })])).toEqual(['Chrome'])
    expect(seriesLabels([trend('Chrome::US', [1], { breakdown_value: ['Chrome', 'US'] })])).toEqual(['Chrome · US'])
    expect(seriesLabels([trend('Power users', [1], { breakdown_value: 12 }), trend('all users', [1], { breakdown_value: 'all' })])).toEqual([
      'Power users', 'all users',
    ])
    expect(seriesLabels([trend('$pageview', [1], { custom_name: 'Visits' })])).toEqual(['Visits'])
  })
  test('cohorts of several series', () => {
    const results = [
      trend('$pageview - Power users', [1], { breakdown_value: 12, custom_name: 'Visits' }),
      trend('$pageview - all users', [1], { breakdown_value: 'all', custom_name: 'Visits' }),
      trend('sign up - Power users', [1], { breakdown_value: 12, order: 1 }),
      trend('sign up - all users', [1], { breakdown_value: 'all', order: 1 }),
    ]
    expect(seriesLabels(results)).toEqual(['Visits · Power users', 'Visits · all users', 'sign up · Power users', 'sign up · all users'])
  })
  test('formulas by cohort are told apart by the id', () => {
    const formula = (order: number, id: number) => trend(`Formula (${'AB'[order]})`, [1], { breakdown_value: id, order })
    const one = [formula(0, 12), formula(0, 13)]
    expect(new Set(seriesLabels(one)).size).toBe(2)
    expect(seriesLabels(one)[1]).toContain('13')
    const both = seriesLabels([...one, formula(1, 12), formula(1, 13)])
    expect(both).toEqual(['Formula (A) · 12', 'Formula (A) · 13', 'Formula (B) · 12', 'Formula (B) · 13'])
  })
  test('cohort names that start the same stay whole', () => {
    const results = ['$pageview', 'sign up'].flatMap((event, order) =>
      ['US - Paid', 'US - Free'].map((name, index) => trend(`${event} - ${name}`, [1], { breakdown_value: 12 + index, order })),
    )
    expect(seriesLabels(results)).toEqual(['$pageview · US - Paid', '$pageview · US - Free', 'sign up · US - Paid', 'sign up · US - Free'])
  })
  test('the same event twice gets letters', () => {
    expect(seriesLabels([trend('$pageview', [1]), trend('$pageview', [1], { order: 1 })])).toEqual(['$pageview (A)', '$pageview (B)'])
  })
  test('the legend of bars names the series, not its last row', () => {
    show(<BarChart title="x" results={two} />)
    expect(screen.getAllByRole('button', { pressed: true }).map((button) => button.textContent)).toEqual(['$pageview', 'Registered'])
  })
})

describe('7. conversion over time has no label', () => {
  const row = { data: [50], days: ['2026-12-01'], count: 1, reached_from_step_count: [10], reached_to_step_count: [5] }
  test('a single line and groups', () => {
    expect(table(<FunnelTrendChart {...time} title="x" results={[row]} />)[0]).toEqual(['Period', 'Conversion'])
    cleanup()
    onScreen = []
    const groups = [{ ...row, breakdown_value: ['Chrome'] }, { ...row, breakdown_value: 'Safari' }]
    expect(table(<FunnelTrendChart {...time} title="x" results={groups} />)[0]).toEqual(['Period', 'Chrome', 'Safari'])
  })
  test('the picked point holds the result as it came', () => {
    const pick = vi.fn()
    show(<FunnelTrendChart {...time} title="x" results={[row]} onPointClick={pick} />)
    fireEvent.keyDown(screen.getByRole('application'), { key: 'End' })
    fireEvent.keyDown(screen.getByRole('application'), { key: 'Enter' })
    expect(pick).toHaveBeenCalledWith({ result: row, resultIndex: 0, index: 0, day: '2026-12-01', value: 50 })
  })
})

describe('8. axis labels', () => {
  test.each([
    [[0, 500_000, 1_000_000, 1_500_000, 2_000_000], { kind: 'numeric', decimals: 0 }, ['0', '500K', '1M', '1.5M', '2M']],
    [[0, 0.2, 0.4, 0.6, 0.8, 1], { kind: 'numeric', decimals: 0 }, ['0', '0.2', '0.4', '0.6', '0.8', '1']],
    [[0, 0.002, 0.004], { kind: 'short' }, ['0', '0.002', '0.004']],
    [[0.001, 0.01, 0.1, 1], { kind: 'numeric' }, ['0.001', '0.01', '0.1', '1']],
    [[1_000_000, 1_002_000, 1_004_000], { kind: 'numeric' }, ['1M', '1.002M', '1.004M']],
    [[0, 0.05, 0.1], { kind: 'percentage_scaled', decimals: 0 }, ['0%', '5%', '10%']],
    [[0, 0.002, 0.004], { kind: 'percentage_scaled' }, ['0%', '0.2%', '0.4%']],
    [[0, 0.5, 1], { kind: 'currency', decimals: 0 }, ['$0', '$0.50', '$1']],
    [[0, 1e17, 2e17], { kind: 'numeric' }, ['0', '1E17', '2E17']],
    [[0, 1e-9, 2e-9], { kind: 'numeric' }, ['0', '1E-9', '2E-9']],
  ] as const)('%j', (ticks, format, labels) => expect(formatTicks(ticks, format)).toEqual(labels))
  test('languages that do not shorten by thousands', () => {
    expect(formatTicks([0, 5000, 10_000, 15_000, 20_000], { kind: 'numeric' }, 'ja-JP')).toEqual(['0', '5000', '1万', '1.5万', '2万'])
    expect(formatTicks([100_000, 150_000, 200_000], { kind: 'numeric' }, 'en-IN')).toEqual(['1L', '1.5L', '2L'])
  })
  test('a small value in short notation is not 0', () => expect(formatValue(0.002, { kind: 'short' })).toBe('0.002'))
  test.each(['line', 'bar'] as const)('every %s axis has different labels', (display) => {
    for (const max of [0.0003, 0.01, 1, 3, 9, 700, 2_000_000, 1_234_567_890]) {
      for (const log of [false, true]) {
        for (const kind of ['numeric', 'short', 'percentage', 'percentage_scaled', 'currency', 'duration', 'duration_ms'] as const) {
          const series = [{ key: 'a', label: 'a', slot: 0, data: [max, max / 900], previous: false }]
          const { yLabels } = layoutSeries({ ...base, series, count: 2, display, log, format: { kind, decimals: 0 } })
          expect(new Set(yLabels).size, `${kind} ${max} ${log} ${yLabels.join()}`).toBe(yLabels.length)
        }
      }
    }
  })
  test('bars use the same labels', () => {
    const { container } = show(
      <BarChart
        title="x"
        orientation="vertical"
        format={{ kind: 'numeric', decimals: 0 }}
        results={[trend('a', [], { aggregated_value: 2_000_000, breakdown_value: 'a' })]}
      />,
    )
    const labels = [...container.querySelectorAll('svg text.muted[text-anchor=end]')].map((text) => text.textContent)
    expect(labels).toEqual(['0', '500K', '1M', '1.5M', '2M'])
  })
})

const base = {
  stacked: false,
  percent: false,
  log: false,
  goals: [],
  format: { kind: 'numeric' as const },
  locale: undefined,
  width: 800,
  height: 300,
  footer: 0,
  measure: (text: string) => text.length * 6,
  ticks: () => [],
}

test('9. a week starts on the date of its bucket unless a week start is given', () => {
  // December 21, 2026 is a Monday.
  const [monday] = parseBuckets(['2026-12-21'], 'UTC')
  expect(bucketTitle(monday!, 'week', 'UTC')).toBe('Dec 21, 2026 – Dec 27, 2026')
  const rows = table(<TimeSeriesChart {...time} interval="week" title="x" results={[trend('a', [5], { days: ['2026-12-14'] })]} />)
  expect(rows[1]![0]).toBe('Dec 14, 2026 – Dec 20, 2026')
})

describe('10. values that only the previous period has', () => {
  const results = [
    trend('Chrome', [], { aggregated_value: 7, breakdown_value: 'Chrome', compare_label: 'current' }),
    trend('Chrome', [], { aggregated_value: 5, breakdown_value: 'Chrome', compare_label: 'previous' }),
    trend('Opera', [], { aggregated_value: 3, breakdown_value: 'Opera', compare_label: 'previous' }),
  ]
  test('table and CSV', async () => {
    const rows = [['Name', 'Value', 'Previous period'], ['Chrome', '7', '5'], ['Opera', '–', '3']]
    expect(table(<BarChart title="x" results={results} />)).toEqual(rows)
    cleanup()
    onScreen = []
    expect(await csv(<BarChart title="x" results={results} />)).toBe('Name,Value,Previous period\r\nChrome,7,5\r\nOpera,,3')
  })
  test('chart, by keyboard', () => {
    show(<BarChart title="x" results={results} />)
    const plot = screen.getByRole('application')
    fireEvent.keyDown(plot, { key: 'End' })
    expect(screen.getByRole('status').textContent).toBe('Opera (previous), Value 3')
  })
  test('legend of a time series', () => {
    const only = [trend('a', [1], { compare_label: 'current' }), trend('b', [1], { order: 1, compare_label: 'previous' })]
    show(<TimeSeriesChart {...time} title="x" results={only} />)
    expect(screen.getAllByRole('button', { pressed: true }).map((button) => button.textContent)).toEqual(['a', 'b'])
  })
})

test('11. the average size leaves out a cohort in progress', () => {
  show(<RetentionTable {...time} title="x" results={[cohort('20', [100, 1]), cohort('21', [300, 1]), cohort('22', [2, 0])]} />)
  expect(screen.getAllByRole('row')[1]!.querySelectorAll('td')[0]!.textContent).toBe('200')
})

test('12. the smallest bar on a log scale can be seen', () => {
  const series: ChartSeries[] = [{ key: 'a', label: 'a', slot: 0, data: [1, 10, 100], previous: false }]
  const { high, low } = layoutSeries({ ...base, series, count: 3, display: 'bar', log: true })
  // From 0.1 to 100: each power of ten is a third of the 266 pixels (300, less 24 below and 10 above).
  expect([0, 1, 2].map((i) => low[0]![i]! - high[0]![i]!)).toEqual([88.67, 177.33, 266].map((n) => expect.closeTo(n, 1) as number))
})

test('13. a sparkline of equal negative values', () => {
  const { container } = render(<Sparkline title="x" data={[-5, -5]} />)
  expect(container.innerHTML).not.toContain('NaN')
  // 0 is at the top, so the line runs along the bottom: 24 high, 3 of padding.
  expect(container.querySelector('path')!.getAttribute('d')).toBe('M3.0 21.0L93.0 21.0')
})

test('14. characters that XML does not allow', () => {
  expect(xmlSafe('a\u0000b\u000bc\ud800d\uffffe')).toBe('abcde')
  expect(xmlSafe('tab\t, line\n, 😀 ü')).toBe('tab\t, line\n, 😀 ü')
})

describe('15. periods in progress', () => {
  test('time series', async () => {
    const chart = <TimeSeriesChart {...time} title="x" results={[trend('a', [4, 2])]} />
    expect(table(chart)).toEqual([
      ['Period', 'Status', 'a'],
      ['Mon, Dec 21, 2026', 'Complete', '4'],
      ['Tue, Dec 22, 2026', 'In progress', '2'],
    ])
    cleanup()
    onScreen = []
    expect((await csv(chart)).split('\r\n')[2]).toBe('"Tue, Dec 22, 2026",In progress,2')
  })
  test('retention', async () => {
    const text = await csv(<RetentionTable {...time} title="x" results={[cohort('01', [9, 8]), cohort('21', [6, 3])]} />)
    const rows = text.split('\r\n').map((row) => row.split(','))
    expect(rows[0]!.at(-1)).toBe('In progress from')
    expect(rows[1]!.at(-1)).toBe('')
    expect(rows[2]!.at(-1)).toBe('Day 1')
  })
})

describe('16. map', () => {
  const country = (code: string) => COUNTRIES.find(([own]) => own === code)
  test('overseas departments are apart from France', () => {
    for (const code of ['GF', 'GP', 'MQ', 'RE', 'YT']) expect(country(code), code).toBeTruthy()
    // French Guiana is west of the middle of the 1000 wide map, France is not.
    expect(country('GF')![1]).toBeLessThan(400)
    const starts = [...country('FR')![3].matchAll(/M(\d+)/g)].map((match) => Number(match[1]) / 2)
    expect(Math.min(...starts)).toBeGreaterThan(450)
  })
  test('Other is not Unknown', () => {
    const value = (breakdown_value: string | null, aggregated_value: number) => trend('x', [], { breakdown_value, aggregated_value })
    const rows = table(<WorldMap title="x" results={[value('DE', 5), value(BREAKDOWN_OTHER, 3), value(null, 2)]} />)
    expect(rows.slice(1)).toEqual([
      ['Germany', 'DE', '5', '50%'],
      ['Other', '–', '3', '30%'],
      ['Unknown', '–', '2', '20%'],
    ])
  })
})

describe('low', () => {
  test('a caution is the last line of the CSV, and below the chart', async () => {
    const chart = (
      <ChartCaution value="Can be wrong, or not">
        <BarChart title="x" results={[trend('Chrome', [], { aggregated_value: 7 })]} />
      </ChartCaution>
    )
    expect((await csv(chart)).split('\r\n').at(-1)).toBe('"Can be wrong, or not"')
    expect(screen.getByText('Can be wrong, or not')).toBeTruthy()
  })

  test('CSV: a formula behind spaces, a leading line break, numbers', () => {
    const rows = ['  =1+1', '\n=1', 'a=1', '-5', ' plain'].map((text) => [cell(text), cell(-5)])
    expect(toCsv({ columns: ['a', 'b'], rows }).split('\r\n').slice(1)).toEqual(["'  =1+1,-5", '"\'\n=1",-5', 'a=1,-5', "'-5,-5", ' plain,-5'])
  })
  test('a stacked running total holds its level at a gap', () => {
    const results = [trend('a', [1, null, 2]), trend('b', [5, 5, 5], { order: 1 })]
    const rows = table(<TimeSeriesChart {...time} title="x" results={results} display="area" stacked cumulative />)
    // The one before the last column.
    expect(rows.slice(1).map((row) => row.at(-2))).toEqual(['1', '1', '3'])
  })
  test('an emoji is kept or dropped as a whole', () => {
    // By code units, the second emoji would be cut in half.
    expect(truncate('😀😀😀😀', 4, (text) => text.length)).toBe('😀…')
    const measure = (text: string) => [...new Intl.Segmenter().segment(text)].length
    expect(truncate('👩‍👩‍👧👩‍👩‍👧👩‍👩‍👧👩‍👩‍👧', 3, measure)).toBe('👩‍👩‍👧👩‍👩‍👧…')
    expect(truncate('😀😀😀😀😀😀', 4, measure, true)).toBe('😀…😀😀')
  })
  test('hidden series carry over between charts', () => {
    const results = [
      trend('Chrome', [6], { breakdown_value: 'Chrome', aggregated_value: 6 }),
      trend('Safari', [3], { breakdown_value: 'Safari', aggregated_value: 3 }),
    ]
    const key = seriesKey(results[1]!)
    expect(toSeries(results)[1]!.key).toBe(key)
    const steps = ['Chrome', 'Safari'].map((value) => [step(0, 5, { breakdown_value: [value] })])
    expect(readFunnel(steps).groups[1]!.key).toBe(key)
    const hidden = [key]
    show(<PieChart title="x" results={results} hidden={hidden} />)
    expect(screen.getByRole('button', { name: 'Safari' }).getAttribute('aria-pressed')).toBe('false')
    cleanup()
    onScreen = []
    show(<BarChart title="x" results={results} hidden={hidden} />)
    expect(screen.getByRole('application').getAttribute('aria-label')).toBe('x. 1 bars.')
    cleanup()
    onScreen = []
    show(<RetentionCurves {...time} title="x" hidden={hidden} results={[cohort('01', [4, 2], { breakdown_value: 'Chrome' }), cohort('01', [4, 2], { breakdown_value: 'Safari' })]} />)
    expect(screen.getByRole('button', { name: 'Safari' }).getAttribute('aria-pressed')).toBe('false')
    cleanup()
    onScreen = []
    const states = (['new', 'dormant'] as const).map((status) => ({ ...trend('a', [1]), status }))
    show(<LifecycleChart {...time} title="x" results={states} hidden={[seriesKey({ order: 0, breakdown_value: 'dormant' })]} />)
    expect(screen.getByRole('button', { name: 'Dormant' }).getAttribute('aria-pressed')).toBe('false')
  })
})
