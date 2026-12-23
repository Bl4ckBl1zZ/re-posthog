import { render, screen, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { expect, test, vi } from 'vitest'

import { type Column, DataTable } from './table'

interface Row {
  id: number
  name: string
  size: number | null
}
const rows: Row[] = [
  { id: 1, name: 'item 10', size: 5 },
  { id: 2, name: 'Item 9', size: null },
  { id: 3, name: 'item 1', size: 40 },
]
const columns: Column<Row>[] = [
  { id: 'name', header: 'Name', cell: (row) => row.name, sortValue: (row) => row.name },
  { id: 'size', header: 'Size', cell: (row) => row.size, sortValue: (row) => row.size, align: 'right' },
  { id: 'other', header: 'Other', cell: () => '-' },
]
const names = () =>
  screen.getAllByRole('row').slice(1).map((row) => within(row).getAllByRole('cell')[0]?.textContent)

test('sorts by clicking a header, with missing values last both ways', async () => {
  const user = userEvent.setup()
  render(<DataTable label="Things" columns={columns} rows={rows} rowKey={(row) => row.id} />)
  expect(names()).toEqual(['item 10', 'Item 9', 'item 1'])
  await user.click(screen.getByRole('button', { name: 'Name' }))
  expect(names()).toEqual(['item 1', 'Item 9', 'item 10'])
  await user.click(screen.getByRole('button', { name: 'Size' }))
  expect(names()).toEqual(['item 10', 'item 1', 'Item 9'])
  await user.click(screen.getByRole('button', { name: 'Size' }))
  expect(names()).toEqual(['item 1', 'item 10', 'Item 9'])
  expect(screen.getByRole('columnheader', { name: 'Size' }).getAttribute('aria-sort')).toBe('descending')
  expect(screen.queryByRole('button', { name: 'Other' })).toBeNull()
})

test('leaves sorting to the server when asked to', async () => {
  const onSortChange = vi.fn()
  const user = userEvent.setup()
  render(
    <DataTable label="Things" columns={columns} rows={rows} rowKey={(row) => row.id} sort={undefined} onSortChange={onSortChange} />,
  )
  await user.click(screen.getByRole('button', { name: 'Name' }))
  expect(onSortChange).toHaveBeenCalledWith({ column: 'name', descending: false })
  expect(names()).toEqual(['item 10', 'Item 9', 'item 1'])
})

test('shows loading, error and empty states', () => {
  const props = { label: 'Things', columns, rowKey: (row: Row) => row.id }
  const { rerender } = render(<DataTable {...props} rows={undefined} />)
  expect(screen.getByRole('region').getAttribute('aria-busy')).toBe('true')
  rerender(<DataTable {...props} rows={undefined} error={new Error('Broken')} />)
  expect(screen.getByRole('alert').textContent).toContain('Broken')
  rerender(<DataTable {...props} rows={[]} empty={<p>None</p>} />)
  expect(screen.getByText('None')).toBeTruthy()
})

test('on a phone each value stays a cell of its own, under the name of its column', () => {
  const phone = { matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }
  const media = vi.spyOn(window, 'matchMedia').mockReturnValue(phone as unknown as MediaQueryList)
  const moved = columns.map((column) => (column.id === 'size' ? { ...column, belowOnPhone: true } : column))
  render(<DataTable label="Things" columns={moved} rows={rows} rowKey={(row) => row.id} />)
  expect(screen.getAllByRole('columnheader').map((header) => header.textContent)).toEqual(['Name', 'Size', 'Other'])
  const row = screen.getAllByRole('row')[1] as HTMLElement
  expect(within(row).getAllByRole('cell')).toHaveLength(3)
  expect(within(row).getByRole('cell', { name: 'item 10' })).toBeTruthy()
  // The visible name of the column is for the eyes: a screen reader has the header.
  expect(within(row).getByRole('cell', { name: '5' }).getAttribute('data-label')).toBe('Size')
  media.mockRestore()
})

test('on a phone a value that is missing is an empty cell, whose label CSS hides', () => {
  const phone = { matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }
  const media = vi.spyOn(window, 'matchMedia').mockReturnValue(phone as unknown as MediaQueryList)
  const moved = columns.map((column) => (column.id === 'size' ? { ...column, belowOnPhone: true, cell: () => null } : column))
  render(<DataTable label="Things" columns={moved} rows={rows} rowKey={(row) => row.id} />)
  const row = screen.getAllByRole('row')[1] as HTMLElement
  const cells = within(row).getAllByRole('cell')
  expect(cells).toHaveLength(3)
  expect(cells[1]?.matches(':empty')).toBe(true)
  expect(cells[1]?.className).toContain('empty:sr-only')
  media.mockRestore()
})

test('on a phone a column that moved can be sorted all the same', async () => {
  const phone = { matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }
  const media = vi.spyOn(window, 'matchMedia').mockReturnValue(phone as unknown as MediaQueryList)
  const moved = columns.map((column) => (column.id === 'size' ? { ...column, belowOnPhone: true } : column))
  render(<DataTable label="Things" columns={moved} rows={rows} rowKey={(row) => row.id} />)
  const sizes = () => screen.getAllByRole('cell').filter((cell) => cell.dataset.label === 'Size').map((cell) => cell.textContent)
  await userEvent.click(screen.getByRole('combobox', { name: 'Sort by' }))
  await userEvent.click(await screen.findByRole('option', { name: 'Size' }))
  const ascending = sizes()
  await userEvent.click(screen.getByRole('button', { name: 'Ascending. Sort descending' }))
  expect(sizes()).not.toEqual(ascending)
  media.mockRestore()
})

test('on a phone nothing goes below a box to tick, which is too narrow', () => {
  const phone = { matches: true, addEventListener: vi.fn(), removeEventListener: vi.fn() }
  const media = vi.spyOn(window, 'matchMedia').mockReturnValue(phone as unknown as MediaQueryList)
  const moved = columns.map((column) => (column.id === 'size' ? { ...column, belowOnPhone: true } : column))
  const pick = { id: 'pick', header: 'Select', hideHeader: true, cell: () => <input type="checkbox" /> }
  render(<DataTable label="Things" columns={[pick, ...moved]} rows={rows} rowKey={(row) => row.id} />)
  const cells = within(screen.getAllByRole('row')[1] as HTMLElement).getAllByRole('cell')
  expect(cells.map(({ style }) => style.gridColumn)).toEqual(['1', '2', '2', '3'])
  expect(screen.getByRole('table').style.gridTemplateColumns).toBe('auto minmax(0, 1fr) auto')
  media.mockRestore()
})
