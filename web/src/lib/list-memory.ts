import { useRouter } from '@tanstack/react-router'
import { useEffect, useRef } from 'react'

import { useTeamId } from '@/app/session'

import { readStored, writeStored } from './stored'

const placeOf = (teamId: number, key: string) => `list:${teamId}:${key}`

/** What a list was last searched, filtered and sorted by, in this project and browser. */
export function rememberedSearch<S>(teamId: number, key: string): S | undefined {
  const value = readStored(placeOf(teamId, key))
  return typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as S) : undefined
}

interface ListMemoryOptions<S> {
  /** Names the list, such as `insights`. The same for `BackLink`. */
  key: string
  search: S
  /** Replaces the search in the address. It must not make a new entry in the history. */
  navigate: (search: S) => void
  /** What is remembered. A page number or an open panel is not. Keys that are not set must be `undefined`. */
  keep: (keyof S)[]
}

const withoutSlash = (path: string) => path.replace(/\/+$/, '')

/** Lists that are open now. Each gets the path of a page that is about to be opened. */
const opened = new Set<(path: string) => void>()

/**
 * Says that a page is opened anew, such as by an entry of a menu that goes there by itself. Call it right before. A list
 * that is open already then keeps its filters. Links outside of the page do not need it.
 */
export function reopen(path: string) {
  for (const tell of opened) tell(withoutSlash(path))
}

/** A link in the frame, such as in the sidebar. One inside of the page that leads to it without a search clears the filters. */
function onClick(event: MouseEvent) {
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
  const link = event.target instanceof Element ? event.target.closest('a') : null
  if (!link || link.target === '_blank' || link.closest('main')) return
  const { pathname, search, origin } = new URL(link.href, window.location.href)
  if (origin === window.location.origin && search === '') reopen(pathname)
}

/**
 * Remembers the search of a list, and brings it back when the page is opened without one, or opened again while it is
 * open. An address with a search of its own wins, so that a shared link shows what was shared.
 */
export function useListMemory<S extends object>({ key, search, navigate, keep }: ListMemoryOptions<S>): void {
  const teamId = useTeamId()
  const router = useRouter()
  // JSON leaves out what is not set.
  const kept = JSON.stringify(Object.fromEntries(keep.map((name) => [name, search[name]])))
  const latest = useRef({ search, navigate, kept })
  useEffect(() => {
    latest.current = { search, navigate, kept }
  })
  /** The list whose memory was looked at already. */
  const known = useRef<string>(undefined)
  /** The same page was opened again. Its address is about to be empty, and nobody has cleared the filters. */
  const isReopened = useRef(false)

  useEffect(() => {
    const tell = (path: string) => {
      // Without filters nothing changes, and a later "Clear" must not be taken for this.
      if (latest.current.kept !== '{}' && path === withoutSlash(router.state.location.pathname)) isReopened.current = true
    }
    if (opened.size === 0) document.addEventListener('click', onClick, true)
    opened.add(tell)
    return () => {
      opened.delete(tell)
      if (opened.size === 0) document.removeEventListener('click', onClick, true)
    }
  }, [router])

  useEffect(() => {
    const place = placeOf(teamId, key)
    const before = kept === '{}' && (known.current !== place || isReopened.current) ? rememberedSearch<Partial<S>>(teamId, key) : undefined
    if (before && Object.keys(before).length > 0) {
      let isOver = false
      // After all else that the page does when it opens. A box to search in may write its empty text into the address first.
      queueMicrotask(() => {
        if (isOver) return
        known.current = place
        isReopened.current = false
        latest.current.navigate({ ...latest.current.search, ...before })
      })
      return () => {
        isOver = true
      }
    }
    known.current = place
    isReopened.current = false
    writeStored(place, JSON.parse(kept))
  }, [teamId, key, kept])
}
