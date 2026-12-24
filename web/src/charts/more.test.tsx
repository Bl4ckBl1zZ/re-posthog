import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react'
import { createRef, type ReactElement } from 'react'
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import {
  type ChartExports,
  ChartExportsSlot,
  FunnelChart,
  LifecycleChart,
  PathsChart,
  PieChart,
  RetentionTable,
  StackedBars,
  TimeSeriesChart,
  writeDate,
} from '.'
import { byBrowser, days, funnel, lifecycle, paths, retention, trend } from './gallery/data'
import { type ChartSeries, layoutSeries, type LayoutInput } from './series/layout'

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

const time = { timezone: 'UTC', computedAt: '2026-12-22T11:00:00Z', interval: 'day' } as const
const week = days(7, '2026-12-16')

test('dates follow a pattern, and text in brackets stays', () => {
  const wall = { year: 2026, month: 3, day: 2, hour: 15, minute: 4, second: 9 }
  expect(writeDate(wall, 'YYYY-MM-DD HH:mm:ss', 'en')).toBe('2026-03-02 15:04:09')
  expect(writeDate(wall, 'MMM D, YY', 'en')).toBe('Mar 2, 26')
  expect(writeDate(wall, 'dddd Do MMMM', 'en')).toBe('Monday 2nd March')
  expect(writeDate({ ...wall, day: 11 }, 'Do', 'en')).toBe('11th')
  expect(writeDate(wall, 'h:mm A', 'en')).toBe('3:04 PM')
  expect(writeDate({ ...wall, hour: 0 }, 'hh a', 'en')).toBe('12 am')
  expect(writeDate(wall, '[Day] D', 'en')).toBe('Day 2')
})

test('turned text takes room from the chart, and bars leave the gap that was asked for', () => {
  const series: ChartSeries[] = [{ key: 'a', label: 'A', slot: 0, data: [1, 2, 3], previous: false }]
  const layout = (more: Partial<LayoutInput>) =>
    layoutSeries({
      series,
      count: 3,
      display: 'bar',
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
      ...more,
    })
  expect(layout({}).bottom - layout({ tilt: 40 }).bottom).toBe(40)
  const slot = (layout({}).right - layout({}).left) / 3
  // A few bars do not fill the chart by themselves.
  expect(layout({}).barWidth).toBeLessThan(30)
  expect(layout({ barGap: 0.5 }).barWidth).toBeCloseTo(slot / 2 - 2)
  expect(layout({ barGap: 0 }).barWidth).toBeCloseTo(slot - 2)
  // Something is always left of a bar.
  expect(layout({ barGap: 5 }).barWidth).toBeGreaterThan(0)
  const goal = { label: 'Target', value: 2, color: 'red', hidesLabel: true, labelAt: 'start' as const }
  expect(layout({ goals: [goal] }).goals[0]).toMatchObject({ color: 'red', hidesLabel: true, labelAt: 'start' })
})

test('a drag over a chart over time gives its first and last period, and is no click', () => {
  const zoom = vi.fn()
  const pick = vi.fn()
  show(<TimeSeriesChart {...time} title="Visits" results={[trend('Visits', 1, week)]} onZoom={zoom} onPointClick={pick} />)
  const plot = screen.getByRole('application')
  const mouse = { pointerType: 'mouse', button: 0, clientY: 60 }
  fireEvent.pointerDown(plot, { ...mouse, clientX: 0 })
  fireEvent.pointerMove(plot, { ...mouse, clientX: 800 })
  fireEvent.pointerUp(plot, { ...mouse, clientX: 800 })
  fireEvent.click(plot, { clientX: 800, clientY: 60 })
  expect(zoom.mock.calls).toEqual([[week[0], week[6]]])
  expect(pick).not.toHaveBeenCalled()

  // A hand is never quite still, and a finger scrolls.
  fireEvent.pointerDown(plot, { ...mouse, clientX: 300 })
  fireEvent.pointerMove(plot, { ...mouse, clientX: 304 })
  fireEvent.pointerUp(plot, { ...mouse, clientX: 304 })
  fireEvent.pointerDown(plot, { ...mouse, pointerType: 'touch', clientX: 0 })
  fireEvent.pointerMove(plot, { ...mouse, pointerType: 'touch', clientX: 800 })
  fireEvent.pointerUp(plot, { ...mouse, pointerType: 'touch', clientX: 800 })
  expect(zoom).toHaveBeenCalledTimes(1)
})

test('the page can draw the marks of notes, also below a period without one', () => {
  const notes = [{ id: 1, date: '2026-12-18T10:00:00Z', content: 'Version 2' }]
  const chart = (style?: 'hover') => (
    <TimeSeriesChart
      {...time}
      title="Visits"
      results={[trend('Visits', 1, week)]}
      annotations={notes}
      annotationStyle={style}
      annotationSlot={({ day, notes: own }) => <button type="button">{`${day}: ${own.map(({ content }) => content).join()}`}</button>}
    />
  )
  const { rerender } = show(chart())
  expect(screen.getByRole('button', { name: '2026-12-18: Version 2' })).toBeTruthy()
  fireEvent.keyDown(screen.getByRole('application'), { key: 'Home' })
  expect(screen.getByRole('button', { name: '2026-12-16:' })).toBeTruthy()
  rerender(chart('hover'))
  expect(screen.queryByRole('button', { name: '2026-12-18: Version 2' })).toBeNull()
})

test('a bar for each series has the values of its breakdown in it', () => {
  const pick = vi.fn()
  const results = byBrowser(3, week).flatMap((result) => [
    { ...result, label: 'Visits', order: 0 },
    { ...result, label: 'Orders', order: 1, aggregated_value: 5 },
  ])
  show(<StackedBars title="Browsers" results={results} onPointClick={pick} percent />)
  const plot = screen.getByRole('application')
  expect(plot.getAttribute('aria-label')).toBe('Browsers. 2 bars.')
  fireEvent.click(screen.getByRole('button', { name: 'Table' }))
  // The head, and each value of each series.
  expect(screen.getAllByRole('row')).toHaveLength(7)
})

test('a pie says names, values and its total as asked', () => {
  const results = byBrowser(2, week).map((result, index) => ({ ...result, aggregated_value: [300, 100][index]! }))
  const { container, rerender } = show(<PieChart title="x" results={results} />)
  const texts = () => [...container.querySelectorAll('svg text')].map(({ textContent }) => textContent)
  expect(texts()).toEqual(['Chrome 75%', 'Safari 25%'])
  rerender(<PieChart title="x" results={results} names={false} showValues total />)
  expect(texts()).toEqual(['300', '100', '400'])
  rerender(<PieChart title="x" results={results} donut labels={false} total={false} />)
  expect(texts()).toEqual([])
})

test('retention can go without an average, and a whole group can be picked', () => {
  const pick = vi.fn()
  const results = retention(4)
  const { rerender } = show(<RetentionTable {...time} title="x" results={results} onPointClick={pick} />)
  expect(screen.getByRole('rowheader', { name: 'Average' })).toBeTruthy()
  const [, second] = screen.getAllByRole('rowheader')
  fireEvent.click(within(second!).getByRole('button'))
  expect(pick).toHaveBeenCalledWith(expect.objectContaining({ cohort: 0, period: 0, result: results[0] }))
  rerender(<RetentionTable {...time} title="x" results={results} mean="none" />)
  expect(screen.queryByRole('rowheader', { name: 'Average' })).toBeNull()
})

test('steps of a funnel and places of paths have room for a button', () => {
  const { unmount } = show(<FunnelChart title="x" results={funnel([9, 3])} stepSlot={(step) => <button type="button">Step {step}</button>} />)
  expect(screen.getAllByRole('button', { name: /^Step \d$/ })).toHaveLength(2)
  unmount()
  onScreen = []
  const seen: { id: string; average: number | null; step: number }[] = []
  show(
    <PathsChart
      title="x"
      results={paths}
      nodeSlot={(node) => {
        seen.push(node)
        return <button type="button">{`More: ${node.id}`}</button>
      }}
    />,
  )
  expect(screen.getAllByRole('button', { name: /^More: / }).length).toBe(new Set(seen.map(({ id }) => id)).size)
  // Nothing comes before the first step, so nobody knows how long it took.
  expect(seen.every(({ step, average }) => (average === null) === (step === 1))).toBe(true)
})

test('a chart gives its table to a menu that is outside of it', () => {
  const slot = createRef<ChartExports>()
  const { unmount } = show(
    <ChartExportsSlot value={slot}>
      <LifecycleChart {...time} title="x" results={lifecycle(week)} showPercentages />
    </ChartExportsSlot>,
  )
  expect(slot.current?.table().rows).toHaveLength(7)
  unmount()
  expect(slot.current).toBeNull()
})
