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

/**
 * Remembers the search of a list, and brings it back when the page is opened without one. An address
 * with a search of its own wins, so that a shared link shows what was shared.
 */
export function useListMemory<S extends object>({ key, search, navigate, keep }: ListMemoryOptions<S>): void {
  const teamId = useTeamId()
  // JSON leaves out what is not set.
  const kept = JSON.stringify(Object.fromEntries(keep.map((name) => [name, search[name]])))
  const latest = useRef({ search, navigate })
  useEffect(() => {
    latest.current = { search, navigate }
  })
  const opened = useRef<string>(undefined)
  useEffect(() => {
    const place = placeOf(teamId, key)
    if (opened.current !== place) {
      opened.current = place
      const before = kept === '{}' ? rememberedSearch<Partial<S>>(teamId, key) : undefined
      if (before && Object.keys(before).length > 0) {
        latest.current.navigate({ ...latest.current.search, ...before })
        return
      }
    }
    writeStored(place, JSON.parse(kept))
  }, [teamId, key, kept])
}
