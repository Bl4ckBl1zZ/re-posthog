import { screen, waitFor, within } from '@testing-library/react'
import { useState } from 'react'
import { expect, test, vi } from 'vitest'

import { usePages } from '@/api/pages'
import { createMockServer, cursorPage, fail } from '@/testing/mock'
import { renderWithData } from '@/testing/render'

import { ErrorBoundary } from './error-boundary'
import { Panel } from './page'
import { DataTable } from './table'

const ITEMS = Array.from({ length: 5 }, (_, id) => ({ id, name: `item ${id}` }))
function List() {
  const pages = usePages<(typeof ITEMS)[number]>(['items'], '/api/items/', { search: 'item' })
  return (
    <DataTable
      label="Items"
      columns={[{ id: 'name', header: 'Name', cell: (row) => row.name }]}
      rows={pages.rows}
      rowKey={(row) => row.id}
      more={pages.more}
      error={pages.error}
    />
  )
}

test('a list is loaded page by page, and a page that fails can be asked for again', async () => {
  const { world, user, rerender } = renderWithData(<div />)
  const server = createMockServer(world, [() => ({ 'GET /api/items/': (request) => cursorPage(request, ITEMS, 2) })])
  // A server behind a proxy that does not know its own name.
  const origins = new Set<string>()
  vi.stubGlobal('fetch', async (request: Request) => {
    origins.add(new URL(request.url).origin)
    const response = await server(request)
    const { origin } = new URL(request.url)
    return new Response((await response.text()).replaceAll(origin, 'http://10.0.0.7'), response)
  })
  rerender(<List />)
  const names = () => screen.getAllByRole('cell').map((cell) => cell.textContent)
  await screen.findByRole('cell', { name: 'item 1' })
  expect(names()).toEqual(['item 0', 'item 1'])
  expect(screen.getByText('The first 2 rows')).toBeTruthy()

  world.intercept = () => fail(500, 'error', 'The server had a problem.')
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  expect(await screen.findByText('The server had a problem.')).toBeTruthy()
  // What was there stays, without a second message above the table.
  expect(names()).toEqual(['item 0', 'item 1'])
  expect(screen.queryByText(/Could not refresh/)).toBeNull()

  world.intercept = null
  await user.click(screen.getByRole('button', { name: 'Try again' }))
  await screen.findByRole('cell', { name: 'item 3' })
  await user.click(screen.getByRole('button', { name: 'Load more' }))
  await screen.findByText('All 5 rows')
  expect(names()).toEqual(ITEMS.map(({ name }) => name))
  expect(screen.queryByRole('button', { name: 'Load more' })).toBeNull()
  expect([...origins]).toEqual([window.location.origin])
  expect(new URLSearchParams(world.requests.at(-1)?.query).get('search')).toBe('item')
})

function Faulty({ broken }: { broken: { now: boolean } }) {
  if (broken.now) throw new Error('secret detail')
  return <p>Works</p>
}

test('a fault in one panel leaves the others, tells no details, and can be tried again', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  const broken = { now: true }
  const { user } = renderWithData(
    <>
      <Panel title="One">
        <Faulty broken={broken} />
      </Panel>
      <Panel title="Two">Fine</Panel>
    </>,
  )
  expect(screen.getByText('Fine')).toBeTruthy()
  const alert = screen.getByRole('alert')
  expect(alert.textContent).toContain('This part does not work')
  expect(alert.textContent).not.toContain('secret')
  broken.now = false
  await user.click(within(alert).getByRole('button', { name: 'Try again' }))
  expect(await screen.findByText('Works')).toBeTruthy()
})

test('a new key takes an old fault away', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  function Switch() {
    const [id, setId] = useState(1)
    return (
      <>
        <button type="button" onClick={() => setId(2)}>
          Next
        </button>
        <ErrorBoundary key={id}>
          <Faulty broken={{ now: id === 1 }} />
        </ErrorBoundary>
      </>
    )
  }
  const { user } = renderWithData(<Switch />)
  expect(screen.getByRole('alert')).toBeTruthy()
  await user.click(screen.getByRole('button', { name: 'Next' }))
  await waitFor(() => expect(screen.getByText('Works')).toBeTruthy())
})
