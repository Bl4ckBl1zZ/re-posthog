import { Link, type LinkProps, useNavigate, useSearch } from '@tanstack/react-router'
import { act, screen, waitFor } from '@testing-library/react'
import { useEffect, useState } from 'react'
import { expect, test, vi } from 'vitest'

import { BackLink } from '@/components/back-link'
import { renderInProject } from '@/testing/render'

import { rememberedSearch, reopen, useListMemory } from './list-memory'
import { useSearchText } from './search-text'
import { readStored, writeStored } from './stored'
import { useSettled } from './use-settled'

interface Search {
  q?: string | undefined
  page?: number | undefined
}

function List({ start = {}, onNavigate }: { start?: Search; onNavigate?: (search: Search) => void }) {
  const [search, setSearch] = useState(start)
  useListMemory<Search>({
    key: 'things',
    search,
    navigate: (next) => {
      onNavigate?.(next)
      setSearch(next)
    },
    keep: ['q'],
  })
  return (
    <>
      <p>Searched for {search.q ?? 'nothing'}</p>
      <button type="button" onClick={() => setSearch({ q: 'growth', page: 3 })}>
        Search
      </button>
      <button type="button" onClick={() => setSearch({ q: undefined })}>
        Clear
      </button>
    </>
  )
}

test('a list comes back as it was left, without its page number', async () => {
  const first = renderInProject(<List />)
  await screen.findByText('Searched for nothing')
  await first.user.click(screen.getByRole('button', { name: 'Search' }))
  expect(rememberedSearch(1, 'things')).toEqual({ q: 'growth' })
  // Another project has a memory of its own.
  expect(rememberedSearch(7, 'things')).toBeUndefined()
  first.unmount()

  const onNavigate = vi.fn()
  const { user } = renderInProject(<List onNavigate={onNavigate} />)
  await screen.findByText('Searched for growth')
  expect(onNavigate).toHaveBeenCalledOnce()
  // Taking the search away is remembered as well.
  await user.click(screen.getByRole('button', { name: 'Clear' }))
  await screen.findByText('Searched for nothing')
  expect(rememberedSearch(1, 'things')).toEqual({})
})

test('an address with a search of its own wins', async () => {
  writeStored('list:1:things', { q: 'growth' })
  const onNavigate = vi.fn()
  renderInProject(<List start={{ q: 'shared' }} onNavigate={onNavigate} />)
  await screen.findByText('Searched for shared')
  expect(onNavigate).not.toHaveBeenCalled()
  expect(rememberedSearch(1, 'things')).toEqual({ q: 'shared' })
})

test('the link back leads to the list as it was', async () => {
  writeStored('list:1:things', { q: 'growth' })
  renderInProject(
    <BackLink to="/project/$teamId/things" memoryKey="things">
      Things
    </BackLink>,
  )
  const link = await screen.findByRole('link', { name: 'Things' })
  expect(link.getAttribute('href')).toBe('/project/1/things?q=growth')
})

test('storage that is broken or full stops nothing', () => {
  localStorage.setItem('broken', '{')
  expect(readStored('broken')).toBeUndefined()
  vi.stubGlobal('localStorage', {
    getItem: () => null,
    setItem: () => {
      throw new Error('Full')
    },
  })
  expect(() => act(() => writeStored('other', 1))).not.toThrow()
})

/** A list whose search is really in the address, in a frame with a sidebar. */
function Page({ field }: { field: 'shared' | 'eager' }) {
  const search = useSearch({ strict: false }) as unknown as Search & { state?: string }
  const navigate = useNavigate()
  const go = (next: object) => void navigate({ to: '.', search: next, replace: true } as never)
  useListMemory<Search & { state?: string }>({ key: 'things', search, navigate: go, keep: ['q', 'state'] })
  return (
    <>
      <nav>
        <Link {...({ to: '/project/$teamId/things', params: { teamId: 1 } } as unknown as LinkProps)}>Things</Link>
      </nav>
      <main>
        <p>{`q=${search.q ?? ''} state=${search.state ?? ''} page=${search.page ?? ''}`}</p>
        {field === 'shared' ? <SharedField /> : <EagerField />}
        <button type="button" onClick={() => go({ page: 3, q: 'growth', state: 'on' })}>
          Filter
        </button>
        <button type="button" onClick={() => go({})}>
          Clear
        </button>
      </main>
    </>
  )
}

function SharedField() {
  const search = useSearch({ strict: false }) as unknown as Search
  const navigate = useNavigate()
  const [text, setText] = useSearchText(search.q, (q) => void navigate({ to: '.', search: (now: object) => ({ ...now, q }), replace: true } as never))
  return <input aria-label="Search" value={text} onChange={(event) => setText(event.target.value)} />
}

/** Writes its text into the address as soon as it is there, as some pages do. */
function EagerField() {
  const navigate = useNavigate()
  const [text, setText] = useState('')
  const settled = useSettled(text)
  useEffect(() => {
    void navigate({ to: '.', search: (now: object) => ({ ...now, q: settled || undefined }), replace: true } as never)
  }, [navigate, settled])
  return <input aria-label="Search" value={text} onChange={(event) => setText(event.target.value)} />
}

const THINGS = '/project/1/things'
const box = () => screen.getByRole('textbox', { name: 'Search' })

test('pressing the open page in the sidebar keeps the filters, and clearing them does not', async () => {
  const { user } = renderInProject(<Page field="shared" />, THINGS)
  await user.click(await screen.findByRole('button', { name: 'Filter' }))
  await screen.findByText('q=growth state=on page=3')
  await user.click(screen.getByRole('link', { name: 'Things' }))
  // What is not remembered begins anew.
  await screen.findByText('q=growth state=on page=')
  await waitFor(() => expect(box()).toHaveProperty('value', 'growth'))
  await user.click(screen.getByRole('link', { name: 'Things' }))
  await screen.findByText('q=growth state=on page=')

  await user.click(screen.getByRole('button', { name: 'Clear' }))
  await screen.findByText('q= state= page=')
  expect(rememberedSearch(1, 'things')).toEqual({})
  // Pressed without filters, it is not remembered for the next "Clear".
  await user.click(screen.getByRole('link', { name: 'Things' }))
  await user.click(screen.getByRole('button', { name: 'Filter' }))
  await screen.findByText('q=growth state=on page=3')
  await user.click(screen.getByRole('button', { name: 'Clear' }))
  await screen.findByText('q= state= page=')
  expect(rememberedSearch(1, 'things')).toEqual({})
})

test('a menu that goes to the open page by itself can say so', async () => {
  const { user, router } = renderInProject(<Page field="shared" />, THINGS)
  await user.click(await screen.findByRole('button', { name: 'Filter' }))
  await screen.findByText('q=growth state=on page=3')
  act(() => {
    reopen(THINGS)
    router.history.push(THINGS)
  })
  await screen.findByText('q=growth state=on page=')
})

test.each(['shared', 'eager'] as const)('what is remembered and a box to search in do not undo each other: %s', async (field) => {
  writeStored('list:1:things', { q: 'growth', state: 'on' })
  renderInProject(<Page field={field} />, THINGS)
  await screen.findByText('q=growth state=on page=')
  // Longer than the box waits.
  await act(() => new Promise((resolve) => setTimeout(resolve, 400)))
  expect(screen.getByText('q=growth state=on page=')).toBeTruthy()
  expect(rememberedSearch(1, 'things')).toEqual({ q: 'growth', state: 'on' })
  if (field === 'shared') expect(box()).toHaveProperty('value', 'growth')
})

test('a box to search in writes once the typing stops, and follows the address', async () => {
  const { user, router } = renderInProject(<Page field="shared" />, `${THINGS}?state=on`)
  await user.type(await screen.findByRole('textbox', { name: 'Search' }), ' ab ')
  await screen.findByText('q=ab state=on page=')
  // What was typed stays as it was typed.
  expect(box()).toHaveProperty('value', ' ab ')
  act(() => router.history.push(`${THINGS}?q=other`))
  await screen.findByText('q=other state= page=')
  expect(box()).toHaveProperty('value', 'other')
  await user.clear(box())
  await screen.findByText('q= state= page=')
})
