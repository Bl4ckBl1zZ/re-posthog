import { render, screen } from '@testing-library/react'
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
