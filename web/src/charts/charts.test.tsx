import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import type { ReactElement } from 'react'
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import {
  BarChart,
  BoxPlot,
  FunnelChart,
  HeatTable,
  LifecycleChart,
  PathsChart,
  PeriodHeatmap,
  PieChart,
  RetentionCurves,
  RetentionTable,
  SingleNumber,
  Sparkline,
  StickinessChart,
  TimeSeriesChart,
  TimeToConvertChart,
  WeekHeatmap,
  WorldMap,
  type TrendResult,
} from '.'
import { readFunnel, sortFunnel } from './funnel'
import { commonOrigin } from './PathsChart'
import { boxes, byBrowser, countries, days, funnel, lifecycle, paths, retention, stickiness, trend, week as hoursOfWeek } from './gallery/data'
import { meanRetention, readRetention } from './retention'
import { layoutPaths } from './sankey'
import { layoutSeries, nearestSeries, type ChartSeries, type LayoutInput } from './series/layout'
import { confidenceBand, cumulate, movingAverage, toSeries, trendLine } from './series/trends'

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

/** Renders and brings everything on screen. */
function show(chart: ReactElement) {
  const result = render(chart)
  act(() => onScreen.forEach((run) => run()))
  return result
}

const time = { timezone: 'UTC', computedAt: '2026-12-22T11:00:00Z', interval: 'day' } as const
const week = days(7, '2026-12-16')

describe('layout', () => {
  const series = (...data: (number | null)[][]): ChartSeries[] =>
    data.map((values, slot) => ({ key: String(slot), label: `S${slot}`, slot, data: values, previous: false }))
  const layout = (input: Partial<LayoutInput> & { series: readonly ChartSeries[] }) =>
    layoutSeries({
      count: input.series[0]?.data.length ?? 0,
      display: 'line',
      stacked: false,
      percent: false,
      log: false,
      goals: [],
      format: { kind: 'numeric' },
      locale: undefined,
      width: 800,
      height: 300,
      footer: 0,
      measure: (text) => text.length * 6,
      ticks: () => [],
      ...input,
    })

  test('a second axis has its own scale, and takes room on the right', () => {
    const [large, small] = series([1000, 500], [2, 1])
    const one = layout({ series: [large!, small!] })
    const two = layout({ series: [large!, { ...small!, axis: 1 }] })
    expect(two.high[1]![1]).toBeCloseTo(two.high[0]![1]!)
    expect(one.high[1]![1]).toBeGreaterThan(one.high[0]![1]! + 50)
    expect(two.rightAxes).toHaveLength(1)
    expect(two.rightAxes[0]!.x).toBeGreaterThan(two.right)
    expect(two.rightAxes[0]!.own!.slot).toBe(small!.slot)
  })
  test('bars and lines share a chart, and each axis has its own scale and look', () => {
    const [bars, line] = series([1000, 500], [1, 10])
    const { kinds, rightAxes, y, grid, high } = layout({
      series: [{ ...bars!, display: 'bar' }, { ...line!, axis: 1, display: 'line' }],
      axes: [{ grid: false, name: 'Orders' }, { log: true }],
    })
    expect(kinds).toEqual(['bar', 'line'])
    expect(grid).toBe(false)
    expect(y.ticks[0]).toBe(0)
    expect(rightAxes).toHaveLength(1)
    expect(high[1]![1]).toBeLessThan(high[1]![0]!)
  })
  test('the axis starts at zero unless told otherwise', () => {
    const ticks = (range: LayoutInput['range'], display: LayoutInput['display'] = 'line') => {
      const { ticks } = layout({ series: series([500, 520]), range, display }).y
      return [ticks[0]!, ticks.at(-1)!]
    }
    expect(ticks(undefined)[0]).toBe(0)
    expect(ticks({ fromZero: true, min: 400 })[0]).toBe(0)
    expect(ticks({ fromZero: false })[0]).toBeGreaterThanOrEqual(480)
    expect(ticks({ fromZero: false }, 'bar')[0]).toBe(0)
    expect(ticks({ fromZero: false, min: 400, max: 600 })).toEqual([400, 600])
    // Nothing between them.
    expect(ticks({ fromZero: false, min: 600, max: 400 })[0]).toBe(0)
  })
  test('a confidence band is as wide as the values vary', () => {
    const { data, to } = confidenceBand([10, 20, null, 30], 0.95)
    // 1.96 * the deviation of 8.165 / the root of 3 values.
    expect(to.map((value) => value && Math.round(value * 100) / 100)).toEqual([19.24, 29.24, null, 39.24])
    expect(Math.round(data[0]! * 100) / 100).toBe(0.76)
    expect(confidenceBand([0, 9], 0.95).data[0]).toBe(0)
    expect(confidenceBand([5], 0.95).data).toEqual([null])
  })
  test('trends and averages leave out what is not complete', () => {
    expect(trendLine([1, 2, 3, 0], 3).map((value) => Math.round(value!))).toEqual([1, 2, 3, 4])
    expect(trendLine([1, null, 3], 3).map((value) => Math.round(value!))).toEqual([1, 2, 3])
    expect(trendLine([1], 1)).toEqual([null])
    expect(trendLine([0, 0, 6], 3)[0]).toBeNull()
    expect(trendLine([-2, 0, 2], 3)[0]).toBe(-2)
    expect(movingAverage([1, 2, 3, null, 5], 2)).toEqual([null, 1.5, 2.5, null, null])
    // Its own line has a place, too.
    const { overlays } = layout({ series: series([1, 2]), overlays: [{ series: 0, kind: 'trend', data: [1, 9] }] })
    expect(overlays[0]!.y[1]).toBeGreaterThanOrEqual(10)
  })
  test('gaps stay gaps', () => {
    const { high } = layout({ series: series([1, null, 3]) })
    expect([...high[0]!].map(Number.isNaN)).toEqual([false, true, false])
  })
  test('one point stands in the middle', () => {
    const { x, left, right } = layout({ series: series([5]) })
    expect(x(0)).toBe((left + right) / 2)
  })
  test('positive and negative values stack away from zero', () => {
    const { high, low, y } = layout({ series: series([3], [-2], [4]), display: 'bar', stacked: true })
    expect(low[2]![0]).toBeCloseTo(y.at(3))
    expect(high[2]![0]).toBeCloseTo(y.at(7))
    expect(low[1]![0]).toBeCloseTo(y.at(0))
    expect(high[1]![0]).toBeCloseTo(y.at(-2))
  })
  test('percent adds up to 100, also when a period is all zero', () => {
    const { high, y } = layout({ series: series([1, 0], [3, 0]), percent: true })
    expect(high[1]![0]).toBeCloseTo(y.at(100))
    expect(high[1]![1]).toBeCloseTo(y.at(0))
  })
  test('log leaves a gap for what it cannot show', () => {
    const { high } = layout({ series: series([0, 5, -1, 100]), log: true })
    expect([...high[0]!].map(Number.isNaN)).toEqual([true, false, true, false])
  })
  test('a goal widens the axis, unless it only shows when crossed', () => {
    const goal = { label: 'Target', value: 500 }
    expect(layout({ series: series([10, 20]), goals: [goal] }).y.ticks.at(-1)).toBeGreaterThanOrEqual(500)
    expect(layout({ series: series([10, 20]), goals: [{ ...goal, displayIfCrossed: true }] }).goals).toEqual([])
  })
  test('the pointer finds the closest line and the bar it is on', () => {
    const lines = layout({ series: series([10, 10], [90, 90]) })
    expect(nearestSeries(lines, 0, 0, lines.y.at(80))).toBe(1)
    const bars = layout({ series: series([10, 10], [90, 90]), display: 'bar' })
    expect(nearestSeries(bars, 0, bars.barX(0, 0) + 1, bars.y.at(80))).toBe(0)
  })
  test.each([
    ['empty', []],
    ['all null', series([null, null])],
    ['all zero', series([0, 0, 0])],
    ['negative', series([-5, -1])],
    ['huge', series([1e300, 9e299])],
    ['500 series', series(...Array.from({ length: 500 }, (_, i) => [i, i * 2, null]))],
  ])('%s gives finite positions in every form', (_, input) => {
    for (const display of ['line', 'area', 'bar'] as const) {
      for (const mode of [{}, { stacked: true }, { percent: true }, { log: true }]) {
        const { y, high, left, right, barWidth } = layout({ series: input, display, ...mode })
        expect(y.ticks.length).toBeGreaterThan(1)
        expect(right).toBeGreaterThan(left)
        expect(Number.isFinite(barWidth)).toBe(true)
        for (const values of high) for (const value of values) expect(Math.abs(value)).not.toBe(Infinity)
      }
    }
  })
})

test('a series keeps its look and shares it with its previous period', () => {
  const results: TrendResult[] = [
    trend('A', 1, week, 10, { compare_label: 'current' }),
    trend('B', 2, week, 10, { order: 1, compare_label: 'current' }),
    trend('A', 3, week, 10, { compare_label: 'previous' }),
  ]
  expect(toSeries(results).map(({ slot, previous }) => [slot, previous])).toEqual([[0, false], [1, false], [0, true]])
})

test('running total skips gaps', () => expect(cumulate([1, null, 2, -1])).toEqual([1, null, 3, 2]))

describe('funnel', () => {
  test('rates and drop-off', () => {
    const [group] = readFunnel(funnel([200, 50, 40])).groups
    expect(group!.steps.map(({ dropped, fromFirst, fromPrevious }) => [dropped, fromFirst, fromPrevious])).toEqual([
      [0, 1, 1],
      [150, 0.25, 0.25],
      [10, 0.2, 0.8],
    ])
  })
  test('an optional step is no barrier', () => {
    const { names, groups } = readFunnel(funnel([200, 50, 100]), [1])
    expect(names.map((name) => name.endsWith('(optional)'))).toEqual([false, true, false])
    expect(groups[0]!.steps.map(({ dropped, fromPrevious }) => [dropped, fromPrevious])).toEqual([
      [0, 1],
      [0, 0.25],
      [100, 0.5],
    ])
  })
  test('a step of any event has a name', () => {
    const steps = funnel([2, 1]).map((step) => ({ ...step, name: null as unknown as string, custom_name: null }))
    expect(readFunnel(steps).names).toEqual(['All events', 'All events'])
  })
  test('nobody entered', () => {
    expect(readFunnel(funnel([0, 0])).groups[0]!.steps[1]).toMatchObject({ dropped: 0, fromFirst: 0, fromPrevious: 0 })
    expect(readFunnel([]).groups).toEqual([])
  })
})

test('values of a funnel in another order keep their colour and their previous period', () => {
  const steps = (value: string, counts: number[], compare_label: 'current' | 'previous', slot?: number) =>
    counts.map((count, order) => ({
      name: `Step ${order}`,
      order,
      count,
      average_conversion_time: null,
      median_conversion_time: null,
      breakdown_value: value,
      compare_label,
      ...(slot !== undefined && { look: { slot } }),
    }))
  const { groups } = readFunnel([
    steps('b', [100, 10], 'current', 7),
    steps('b', [100, 90], 'previous', 7),
    steps('a', [50, 40], 'current'),
    steps('a', [50, 1], 'previous'),
  ])
  const shown = (order?: string) => sortFunnel(groups, order).map(({ label, previous, slot }) => `${label}${previous ? '-' : ''}${slot}`)
  expect(shown()).toEqual(['b7', 'b-7', 'a1', 'a-1'])
  expect(shown('breakdown_value')).toEqual(['a1', 'a-1', 'b7', 'b-7'])
  expect(shown('-total_conversion')).toEqual(['a1', 'a-1', 'b7', 'b-7'])
  expect(shown('step_1_conversion')).toEqual(['b7', 'b-7', 'a1', 'a-1'])
  expect(shown('step_9_average_time')).toEqual(shown())
})

test('paths leave out what all addresses begin with', () => {
  const link = (source: string, target: string) => ({ source, target, value: 1, average_conversion_time: 1 })
  expect(commonOrigin([link('1_https://a.example/x', '2_signed up')])).toBe('https://a.example')
  expect(commonOrigin([link('1_https://a.example/x', '2_https://b.example/x')])).toBe('')
  expect(commonOrigin([link('1_/x', '2_signed up')])).toBe('')

  const results = [link('1_https://a.io/x', '2_https://a.io/y')]
  const names = (container: HTMLElement) => [...container.querySelectorAll('svg text')].map((text) => text.textContent).join(' ')
  const { container, rerender } = show(<PathsChart title="x" results={results} />)
  expect(names(container)).toContain('/x')
  expect(names(container)).not.toContain('https://a.io')
  rerender(<PathsChart title="x" results={results} wholeAddresses />)
  expect(names(container)).toContain('https://a.io/x')
})

describe('retention', () => {
  const results = retention(4)
  const time = { timezone: 'Europe/Berlin', computedAt: '2026-12-30T12:00:00Z', interval: 'day' as const }
  test('periods can begin at 1', () => {
    const names = (start?: number) => readRetention(results, 'day', 'total', time, undefined, undefined, start).periods
    expect(names()[0]).toBe('Day 0')
    expect(names(1).slice(0, 2)).toEqual(['Day 1', 'Day 2'])
  })
  test('curves can have the average, or show one period from cohort to cohort', () => {
    const { container, rerender } = show(<RetentionCurves {...time} title="x" results={results} withAverage />)
    expect(container.textContent).toContain('Average')
    rerender(<RetentionCurves {...time} title="x" results={results} withAverage period={1} />)
    expect(container.textContent).not.toContain('Average')
  })
  const read = (computedAt: string) => readRetention(results, 'day', 'total', { timezone: 'Europe/Berlin', computedAt })
  test('the future is empty and the current period is marked', () => {
    // Cohorts start on December 1 to 4; it is the 4th.
    const { cohorts } = read('2026-12-04T12:00:00Z')
    expect(cohorts.map(({ incompleteFrom }) => incompleteFrom)).toEqual([3, 2, 1, 0])
    expect(cohorts[2]!.counts.map((count) => count === null)).toEqual([false, false, true, true])
  })
  test('the average is weighted and leaves unfinished periods out', () => {
    const data = read('2026-12-04T12:00:00Z')
    const mean = meanRetention(data, 'weighted')
    const [first, second] = data.cohorts
    expect(mean[0]).toBe(100)
    expect(mean[1]).toBeCloseTo(((first!.counts[1]! + second!.counts[1]!) / (first!.size + second!.size)) * 100)
    expect(mean[3]).toBeNull()
  })
})

test('paths keep amounts, and skip links that do not go forward', () => {
  const box = { left: 0, right: 100, top: 0, bottom: 100, gap: 4 }
  const { nodes, links, steps } = layoutPaths(paths, box)
  expect(steps).toBe(5)
  expect(links).toHaveLength(paths.length)
  for (const { y, height } of nodes) {
    expect(y).toBeGreaterThanOrEqual(0)
    expect(y + height).toBeLessThanOrEqual(100.5)
  }
  const bad = { value: 1, average_conversion_time: 0 }
  expect(
    layoutPaths([{ source: '2_/a', target: '1_/b', ...bad }, { source: '/a', target: '/b', ...bad }], box),
  ).toMatchObject({ nodes: [], skipped: 2 })
})

describe('components', () => {
  test('nothing is drawn before it is on screen', () => {
    const { container } = render(<TimeSeriesChart {...time} title="Visits" results={byBrowser(3, week)} />)
    expect(container.querySelector('canvas')).toBeNull()
    act(() => onScreen.forEach((run) => run()))
    expect(container.querySelector('canvas')).not.toBeNull()
  })

  test('keyboard reads values and picks one', () => {
    const pick = vi.fn()
    const results = byBrowser(2, week)
    show(<TimeSeriesChart {...time} title="Visits" results={results} onPointClick={pick} />)
    const plot = screen.getByRole('application')
    fireEvent.keyDown(plot, { key: 'End' })
    expect(within(plot).getByRole('status').textContent).toContain('Tue, Dec 22, 2026 (in progress), Chrome')
    fireEvent.keyDown(plot, { key: 'ArrowDown' })
    fireEvent.keyDown(plot, { key: 'ArrowLeft' })
    fireEvent.keyDown(plot, { key: 'Enter' })
    expect(pick).toHaveBeenCalledWith({
      result: results[1],
      resultIndex: 1,
      index: 5,
      day: '2026-12-21',
      value: results[1]!.data[5],
    })
  })

  test('the legend hides, and Shift shows only one', () => {
    const change = vi.fn()
    show(<TimeSeriesChart {...time} title="Visits" results={byBrowser(3, week)} onHiddenChange={change} />)
    const button = (name: string) => screen.getByRole('button', { name })
    fireEvent.click(button('Chrome'))
    expect(button('Chrome').getAttribute('aria-pressed')).toBe('false')
    fireEvent.click(button('Safari'), { shiftKey: true })
    expect(change.mock.lastCall![0]).toHaveLength(2)
    expect(button('Safari').getAttribute('aria-pressed')).toBe('true')
  })

  test('table shows every value, with the previous period', () => {
    const results = [
      trend('Visits', 1, week, 100, { compare_label: 'current' }),
      trend('Visits', 2, days(7, '2026-12-09'), 100, { compare_label: 'previous' }),
    ]
    show(<TimeSeriesChart {...time} title="Visits" results={results} />)
    fireEvent.click(screen.getByRole('button', { name: 'Table' }))
    expect(screen.getAllByRole('columnheader').map((head) => head.textContent)).toEqual([
      'Period', 'Status', 'Previous period', 'Visits', 'Visits (previous)',
    ])
    expect(screen.getAllByRole('row')).toHaveLength(8)
    expect(screen.getByText('Wed, Dec 9, 2026')).toBeTruthy()
  })

  test('500 series give a short legend and a table that says what is left out', () => {
    show(<TimeSeriesChart {...time} title="Visits" results={byBrowser(500, week)} />)
    expect(screen.getByRole('button', { name: 'Show all 500' })).toBeTruthy()
    fireEvent.click(screen.getByRole('button', { name: 'Table' }))
    expect(screen.getByText('452 more columns are in the CSV.')).toBeTruthy()
  })

  const LONG = 'long '.repeat(400)
  const empty = [
    <TimeSeriesChart {...time} key="a" title="x" results={[]} />,
    <BarChart key="b" title="x" results={[]} />,
    <PieChart key="c" title="x" results={[]} />,
    <SingleNumber key="d" title="x" value={null} />,
    <WorldMap key="e" title="x" results={[]} />,
    <HeatTable key="f" title="x" name="x" columns={[]} rows={[]} />,
    <FunnelChart key="g" title="x" results={[]} />,
    <TimeToConvertChart
      key="h"
      title="x"
      results={{ bins: [], average_conversion_time: null, median_conversion_time: null }}
    />,
    <RetentionTable {...time} key="i" title="x" results={[]} />,
    <RetentionCurves {...time} key="j" title="x" results={[]} />,
    <PathsChart key="k" title="x" results={[]} />,
    <StickinessChart key="l" title="x" interval="day" results={[]} />,
    <LifecycleChart {...time} key="m" title="x" results={[]} />,
  ]
  test.each(empty.map((chart) => [(chart.type as { name: string }).name, chart]))('%s without data says so', (_, chart) => {
    show(chart)
    expect(screen.getByText('No data for this period')).toBeTruthy()
  })

  test('every chart renders data, and names itself', () => {
    const odd = [0, -5, 1e18, 3].map((value, i) =>
      trend(LONG, i, week, 1, { aggregated_value: value, breakdown_value: `${i} ${LONG}` }),
    )
    const charts = [
      <BarChart key="a" title="x" results={odd} />,
      <BarChart key="b" title="x" results={odd} orientation="vertical" />,
      <PieChart key="c" title="x" results={odd} donut />,
      <WorldMap key="d" title="x" results={countries} />,
      <FunnelChart key="e" title="x" results={[funnel([9, 3], LONG), funnel([5, 0], 'b')]} direction="down" />,
      <FunnelChart key="f" title="x" results={funnel([9, 3, 0])} />,
      <RetentionTable {...time} key="g" title="x" results={retention(5)} />,
      <RetentionCurves {...time} key="h" title="x" results={retention(5)} />,
      <PathsChart key="i" title="x" results={paths} />,
      <StickinessChart key="j" title="x" interval="week" results={[stickiness(LONG, 0)]} />,
      <LifecycleChart {...time} key="k" title="x" results={lifecycle(week)} />,
    ]
    for (const chart of charts) {
      const { container, unmount } = show(chart)
      expect(screen.getByRole('figure', { name: 'x' })).toBeTruthy()
      expect(container.innerHTML).not.toMatch(/NaN|Infinity|undefined/)
      unmount()
      onScreen = []
    }
  })

  test('retention cells pick a cohort and period', () => {
    const pick = vi.fn()
    const results = retention(4)
    show(<RetentionTable {...time} title="x" results={results} onPointClick={pick} />)
    fireEvent.click(screen.getAllByRole('button', { name: /Day 2: / })[1]!)
    expect(pick).toHaveBeenCalledWith(expect.objectContaining({ cohort: 1, period: 2 }))
  })

  test('a number says the direction in words', () => {
    show(<SingleNumber title="Load" value={3} previous={2} upIsGood={false} />)
    expect(screen.getByText(/Up 50%/)).toBeTruthy()
  })

  test('sparkline reads out its range', () => {
    render(<Sparkline title="Visits" data={[3, null, 9, 1]} />)
    expect(screen.getByRole('img').getAttribute('aria-label')).toBe('Visits: from 3 to 1, lowest 1, highest 9')
  })
})

describe('box plot', () => {
  const box = { day: '2026-12-16', count: 9, min: 1, p25: 10, median: 12, p75: 20, max: 500, mean: 14, series_index: 0, series_label: 'Price' }
  const none = { day: '2026-12-17', count: 0, min: 0, p25: 0, median: 0, p75: 0, max: 0, mean: 0, series_index: 0, series_label: 'Price' }

  test('periods without events have no box, and lines stop before far values', () => {
    const { container } = show(<BoxPlot {...time} title="Prices" results={[box, none]} />)
    expect(container.querySelectorAll('[data-box]').length).toBe(1)
    expect(screen.getByText(/some values are further away/)).toBeTruthy()
    // 500 would need an axis of that length.
    expect(screen.queryByText('500')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Table' }))
    expect(screen.getByRole('cell', { name: '500' })).toBeTruthy()
  })

  test('shows the far values if asked', () => {
    show(<BoxPlot {...time} title="Prices" results={[box, none]} outliers />)
    expect(screen.queryByText(/some values are further away/)).toBeNull()
    expect(screen.getByText('500')).toBeTruthy()
  })

  test('hides a series', () => {
    const both = ['One', 'Two'].flatMap((name, index) => boxes(name, index, week))
    const { container } = show(<BoxPlot {...time} title="Prices" results={both} />)
    expect(container.querySelectorAll('[data-box]').length).toBe(12)
    fireEvent.click(screen.getByRole('button', { name: 'Two' }))
    expect(container.querySelectorAll('[data-box]').length).toBe(6)
    fireEvent.click(screen.getByRole('button', { name: 'One' }))
    expect(container.querySelectorAll('[data-box]').length).toBe(0)
  })
})

describe('heat maps', () => {
  test('the week starts on the wanted day, and totals have no colour', () => {
    const { rerender } = show(<WeekHeatmap title="Hours" result={hoursOfWeek} />)
    const names = () => screen.getAllByRole('rowheader').map(({ textContent }) => textContent)
    expect(names()).toEqual(['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday', 'All days'])
    const monday = within(screen.getByRole('row', { name: /^Monday/ })).getAllByRole('cell')
    expect(monday.length).toBe(25)
    expect(monday[0]!.textContent).toBe('0')
    expect(monday[10]!.style.background).not.toBe('')
    expect(monday[24]!.style.background).toBe('')
    rerender(<WeekHeatmap title="Hours" result={hoursOfWeek} weekStart={0} />)
    expect(names().slice(0, 2)).toEqual(['Sunday', 'Monday'])
  })

  test('periods by series tell which value was picked', () => {
    const pick = vi.fn()
    show(<PeriodHeatmap {...time} title="Browsers" results={byBrowser(3, week)} onPointClick={pick} />)
    expect(screen.getByRole('columnheader', { name: 'Safari' })).toBeTruthy()
    const second = screen.getAllByRole('row')[2]!
    fireEvent.click(within(second).getAllByRole('button')[1]!)
    expect(pick).toHaveBeenCalledWith(expect.objectContaining({ resultIndex: 1, index: 1, day: week[1] }))
  })
})
