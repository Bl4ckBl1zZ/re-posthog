import { render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { useState } from 'react'
import { expect, test, vi } from 'vitest'

import { watchSight } from '@/testing/in-sight'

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
  expect(screen.getByRole('group').getAttribute('aria-busy')).toBe('true')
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
  expect(screen.getByRole('table').style.gridTemplateColumns).toBe('auto minmax(9rem, 1fr) auto')
  media.mockRestore()
})

function Picking({ onChange }: { onChange: (selected: string[]) => void }) {
  const [selected, setSelected] = useState<Set<string>>(new Set())
  return (
    <DataTable
      label="Things"
      columns={columns}
      rows={rows}
      rowKey={(row) => row.id}
      defaultSort={{ column: 'name', descending: false }}
      selection={{
        selected,
        onChange: (next) => {
          setSelected(next)
          onChange([...next].toSorted())
        },
      }}
    />
  )
}

test('ticks all rows, one row, and with Shift all between two, in the order that is shown', async () => {
  const onChange = vi.fn()
  const user = userEvent.setup()
  render(<Picking onChange={onChange} />)
  await user.click(screen.getByRole('checkbox', { name: 'Select all rows' }))
  expect(onChange).toHaveBeenLastCalledWith(['1', '2', '3'])
  await user.click(screen.getByRole('checkbox', { name: 'Deselect all rows' }))
  expect(onChange).toHaveBeenLastCalledWith([])

  // Shown as 3, 2, 1.
  const boxes = screen.getAllByRole('checkbox', { name: 'Select this row' })
  await user.click(boxes[1] as HTMLElement)
  expect(onChange).toHaveBeenLastCalledWith(['2'])
  expect(screen.getByRole('checkbox', { name: 'Select all rows' }).getAttribute('aria-checked')).toBe('mixed')
  await user.click(boxes[1] as HTMLElement)
  await user.click(boxes[0] as HTMLElement)
  await user.keyboard('{Shift>}')
  await user.click(boxes[2] as HTMLElement)
  await user.keyboard('{/Shift}')
  expect(onChange).toHaveBeenLastCalledWith(['1', '2', '3'])
})

test('a click on a row is one, but not on what can be pressed in it', async () => {
  const [onRowClick, onEdit] = [vi.fn(), vi.fn()]
  const user = userEvent.setup()
  const edit = { id: 'edit', header: 'Edit', cell: () => <button onClick={onEdit}>Edit</button> }
  render(<DataTable label="Things" columns={[...columns, edit]} rows={rows} rowKey={(row) => row.id} onRowClick={onRowClick} />)
  await user.click(screen.getAllByRole('button', { name: 'Edit' })[0] as HTMLElement)
  expect(onEdit).toHaveBeenCalledOnce()
  expect(onRowClick).not.toHaveBeenCalled()
  await user.click(screen.getByRole('cell', { name: 'Item 9' }))
  expect(onRowClick).toHaveBeenLastCalledWith(rows[1])
  ;(screen.getAllByRole('row')[3] as HTMLElement).focus()
  await user.keyboard('{Enter}')
  expect(onRowClick).toHaveBeenLastCalledWith(rows[2])
})

test('a row opens to show more, if it has more', async () => {
  const user = userEvent.setup()
  render(<DataTable label="Things" columns={columns} rows={rows} rowKey={(row) => row.id} expand={(row) => (row.size === null ? null : <p>More about {row.name}</p>)} />)
  const arrows = screen.getAllByRole('button', { name: 'Show details' })
  expect(arrows).toHaveLength(2)
  await user.click(arrows[0] as HTMLElement)
  expect(screen.getByText('More about item 10')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Hide details' }))
  expect(screen.queryByText('More about item 10')).toBeNull()
})

test('the menu of a row has what can be done with it, and says why something cannot', async () => {
  const [onCopy, onRowClick] = [vi.fn(), vi.fn()]
  const user = userEvent.setup()
  render(
    <DataTable
      label="Things"
      columns={columns}
      rows={rows}
      rowKey={(row) => row.id}
      onRowClick={onRowClick}
      rowMenu={(row) =>
        row.size === null ? [] : [{ label: 'Copy', onSelect: () => void onCopy(row.id) }, false, { label: 'Delete', danger: true, separator: true, disabledReason: 'It is in use' }]
      }
    />,
  )
  const menus = screen.getAllByRole('button', { name: 'More' })
  expect(menus).toHaveLength(2)
  await user.click(menus[1] as HTMLElement)
  expect((await screen.findByRole('menuitem', { name: /Delete.*It is in use/ })).getAttribute('aria-disabled')).toBe('true')
  await user.click(screen.getByRole('menuitem', { name: 'Copy' }))
  expect(onCopy).toHaveBeenCalledWith(3)
  expect(onRowClick).not.toHaveBeenCalled()
})

test('columns are chosen, ordered, and stay so', async () => {
  const user = userEvent.setup()
  const headers = () => screen.getAllByRole('columnheader').map((header) => header.textContent)
  const table = <DataTable label="Things" columns={columns} rows={rows} rowKey={(row) => row.id} columnChoice={{ key: 'things', defaults: ['name', 'size'] }} />
  const { unmount } = render(table)
  expect(headers()).toEqual(['Name', 'Size'])
  await user.click(screen.getByRole('button', { name: 'Configure columns' }))
  await user.click(await screen.findByRole('button', { name: 'Show Other' }))
  await user.click(screen.getByRole('button', { name: 'Hide Name' }))
  screen.getByRole('button', { name: 'Move Other' }).focus()
  await user.keyboard('{ArrowUp}')
  await user.click(screen.getByRole('button', { name: 'Save' }))
  await waitFor(() => expect(headers()).toEqual(['Other', 'Size']))
  unmount()

  render(table)
  expect(headers()).toEqual(['Other', 'Size'])
  await user.click(screen.getByRole('button', { name: 'Configure columns' }))
  await user.click(await screen.findByRole('button', { name: 'Reset to defaults' }))
  await waitFor(() => expect(headers()).toEqual(['Name', 'Size']))
})

test('the next page loads when the end is in sight, but not over and over after a failure', () => {
  const sight = watchSight()
  const load = vi.fn()
  const show = (more: { isLoading?: boolean; error?: Error }) => (
    <DataTable label="Things" columns={columns} rows={rows} rowKey={(row) => row.id} autoLoad more={{ hasMore: true, isLoading: false, error: null, load, ...more }} />
  )
  const { rerender } = render(show({}))
  sight.reach()
  expect(load).toHaveBeenCalledOnce()
  rerender(show({ isLoading: true }))
  sight.reach()
  rerender(show({ error: new Error('Broken') }))
  sight.reach()
  expect(load).toHaveBeenCalledOnce()
  expect(screen.getByRole('button', { name: 'Try again' })).toBeTruthy()
})

test('the third click on a header gives the order back that the list had', async () => {
  const user = userEvent.setup()
  render(<DataTable label="Things" columns={columns} rows={rows} rowKey={(row) => row.id} />)
  for (let click = 0; click < 3; click += 1) await user.click(screen.getByRole('button', { name: 'Name' }))
  expect(names()).toEqual(['item 10', 'Item 9', 'item 1'])
})
