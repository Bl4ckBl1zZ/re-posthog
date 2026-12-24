import { act, screen } from '@testing-library/react'
import { useState } from 'react'
import { expect, test, vi } from 'vitest'

import { BackLink } from '@/components/back-link'
import { renderInProject } from '@/testing/render'

import { rememberedSearch, useListMemory } from './list-memory'
import { readStored, writeStored } from './stored'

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
