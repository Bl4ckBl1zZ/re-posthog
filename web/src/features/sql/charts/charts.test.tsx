import { render, screen, within } from '@testing-library/react'
import { beforeEach, expect, test, vi } from 'vitest'

import type { Rows } from '../chart-data'
import { SqlChart, storedSql } from '../sql-chart'
import { SqlTable } from '../sql-table'

// Nothing has a size here, and a chart waits until it has one and is seen.
beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(600)
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      seen: (entries: { isIntersecting: boolean }[]) => void
      constructor(seen: (entries: { isIntersecting: boolean }[]) => void) {
        this.seen = seen
      }
      observe() {
        this.seen([{ isIntersecting: true }])
      }
      disconnect() {}
    },
  )
})

function show(display: string, columns: string[], types: string[], results: unknown[][], chartSettings: object = {}) {
  const query = { kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: 'SELECT 1' }, display, chartSettings }
  const stored = storedSql(query, { results, columns, types: columns.map((name, index) => [name, types[index]!] as const) })
  if (!stored || !('chart' in stored)) throw new Error('This is no chart.')
  expect(stored.chart.display).toBe(display)
  return render(<SqlChart {...stored.chart} title="Chart" timezone="UTC" />)
}

test('a heat map is a table with colours', () => {
  show('TwoDimensionalHeatmap', ['a', 'b', 'n'], ['String', 'String', 'UInt64'], [['x', 'one', 1], ['y', 'one', 9]])
  const cells = screen.getAllByRole('cell')
  expect(cells.map(({ textContent }) => textContent)).toEqual(['1', '9'])
  expect(cells[1]?.getAttribute('style')).toContain('rgb(37, 99, 235)')
})

test('points, boxes, shares and a number with its change are drawn', () => {
  const points = show('ScatterPlot', ['a', 'b'], ['Int64', 'Int64'], [[1, 2], [2, 3], [3, null]])
  expect(points.container.querySelectorAll('circle')).toHaveLength(2)
  points.unmount()

  const boxes = show('BoxPlot', ['day', 'min', 'p25', 'median', 'mean', 'p75', 'max'], ['String', ...Array.from({ length: 6 }, () => 'Float64')], [['Mon', 1, 2, 3, 3, 4, 5]])
  expect(boxes.container.querySelectorAll('[data-box]')).toHaveLength(1)
  boxes.unmount()

  const shares = show('ActionsProportionBar', ['name', 'n'], ['String', 'Int64'], [['a', 30], ['b', 10], ['c', -5]], { pie: { valueDisplay: 'percentage' } })
  expect(shares.container.querySelectorAll('[data-part]')).toHaveLength(2)
  expect(shares.container.textContent).toContain('75%')
  shares.unmount()

  show('Metric', ['day', 'n'], ['Date', 'Int64'], [['2026-01-01', 10], ['2026-01-02', 15]])
  expect(screen.getByText('15')).toBeTruthy()
  expect(screen.getByText('+50%')).toBeTruthy()
})

test('a pie has its values on the slices, the total below and no legend', () => {
  const rows = [['paid', 750], ['open', 250]]
  const texts = (chartSettings: object = {}) => {
    const { container, unmount } = show('ActionsPie', ['state', 'n'], ['String', 'Int64'], rows, chartSettings)
    const found = [...container.querySelectorAll('svg text')].map(({ textContent }) => textContent)
    const hasLegend = container.querySelector('[data-legend]') !== null
    unmount()
    return { found, hasLegend }
  }
  expect(texts()).toEqual({ found: ['750', '250', '1,000'], hasLegend: false })
  expect(texts({ pie: { valueDisplay: 'percentage', showTotal: false } }).found).toEqual(['75%', '25%'])
  expect(texts({ pie: { sliceContent: 'labels' }, showLegend: true })).toEqual({ found: ['paid', 'open'], hasLegend: true })
})

test('horizontal bars and boxes have axes with the stored settings', () => {
  const bars = (chartSettings: object = {}) => show('ActionsBarValue', ['state', 'n'], ['String', 'Int64'], [['paid', 750], ['open', 250]], chartSettings)
  const usual = bars()
  // Values are only there when somebody asks for them.
  expect(usual.container.textContent).not.toContain('750')
  expect(usual.container.querySelectorAll('[stroke="var(--chart-grid)"]').length).toBeGreaterThan(1)
  usual.unmount()
  const chosen = bars({ showValuesOnSeries: true, xAxisLabel: 'State', leftYAxisSettings: { label: 'Orders', showGridLines: false } })
  expect(chosen.container.querySelectorAll('[data-value-box]')).toHaveLength(2)
  expect(chosen.container.querySelectorAll('[stroke="var(--chart-grid)"]')).toHaveLength(0)
  for (const text of ['State', 'Orders', '750']) expect(screen.getByText(text)).toBeTruthy()
  chosen.unmount()

  const columns = ['day', 'min', 'p25', 'median', 'mean', 'p75', 'max']
  const types = ['String', ...Array.from({ length: 6 }, () => 'Float64')]
  const look = { xAxisLabel: 'Day', showXAxisTicks: false, leftYAxisSettings: { label: 'Seconds', scale: 'logarithmic', showGridLines: false } }
  const boxes = show('BoxPlot', columns, types, [['Mon', 1, 2, 3, 3, 4, 5], ['Tue', -1, 2, 3, 3, 4, 5]], look)
  expect(boxes.container.querySelectorAll('[data-box]')).toHaveLength(1)
  expect(boxes.container.querySelectorAll('[stroke="var(--chart-grid)"]')).toHaveLength(0)
  expect(boxes.container.textContent).toContain('Without a place on a logarithmic axis: 1')
  for (const text of ['Day', 'Seconds']) expect(screen.getByText(text)).toBeTruthy()
  expect(screen.queryByText('Mon')).toBeNull()
})

test('horizontal bars of several columns stand in groups, with lines and dates as they were chosen', () => {
  const { container } = show('ActionsBarValue', ['day', 'paid', 'open'], ['Date', 'Int64', 'Int64'], [['2026-01-31', 750, 20], ['2026-02-01', 250, 30]], {
    xAxisDateFormat: 'DD/MM/YYYY',
    showLegend: true,
    goalLines: [{ label: 'Target', value: 900 }, { label: 'Mean', value: 0, calculation: 'mean' }, { label: 'Not yet', value: 5000, displayIfCrossed: true }],
  })
  expect(container.querySelectorAll('[data-bar]')).toHaveLength(4)
  expect(container.querySelectorAll('[data-goal]')).toHaveLength(2)
  for (const text of ['31/01/2026', '01/02/2026', 'Target', 'Mean', 'paid', 'open']) expect(screen.getByText(text)).toBeTruthy()
  // The axis reaches as far as the line, although no bar does.
  expect(screen.getByRole('application').getAttribute('aria-label')).toBe('Chart. 4 bars. Target: 900 Mean: 262.5')
})

test('a pie has all parts, in the order of the query', () => {
  const rows = Array.from({ length: 12 }, (_, index) => [`part ${index}`, index + 1])
  const { container } = show('ActionsPie', ['name', 'n'], ['String', 'Int64'], rows, { showLegend: true })
  expect(container.querySelectorAll('svg > path[stroke="var(--color-surface)"][stroke-width="2"]')).toHaveLength(12)
  expect(container.textContent).not.toContain('smaller values')
  expect(within(screen.getByRole('list', { name: 'Series' })).getAllByRole('button')[0]?.textContent).toBe('part 0')
})

test('a kind that does not exist here is a table', () => {
  const query = { kind: 'DataVisualizationNode', source: { kind: 'HogQLQuery', query: 'SELECT 1' }, display: 'WorldMap' }
  const stored = storedSql(query, { results: [[1]], columns: ['n'] })
  expect(stored).toMatchObject({ table: { instead: 'WorldMap' } })
})

test('a table is turned round, and columns stay at the left', () => {
  const data: Rows = { columns: ['a', 'b'], types: ['String', 'Int64'], rows: [['x', 1], ['y', 2]] }
  const headers = () => screen.getAllByRole('columnheader').map(({ textContent }) => textContent)
  const { rerender } = render(<SqlTable title="Rows" data={data} look={{ pinnedColumns: ['b'] }} />)
  expect(headers()).toEqual(['b', 'a'])
  rerender(<SqlTable title="Rows" data={data} look={{ transpose: true }} />)
  expect(headers()).toEqual(['Column', '1', '2'])
  expect(screen.getAllByRole('row').at(-1)?.textContent).toBe('b12')
})
