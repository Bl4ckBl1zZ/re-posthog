import { useRouter, useRouterState } from '@tanstack/react-router'
import { useEffect, useRef } from 'react'

import type { HogQlFilters } from './api'
import { takeArrival } from './arrival'
import type { OutputTab } from './store'

/** What the address of the page has behind the `#`, as in PostHog. Servers never see that part. */
export interface Address {
  q?: string
  insight?: string
  output_tab?: OutputTab
  filters?: HogQlFilters
}

/** Longer addresses do not work in all browsers and chat programs. The tab still has its text. */
const LONGEST = 30_000

export function writeAddress({ q, insight, output_tab, filters }: Address): string {
  const parts: string[] = []
  const add = (key: string, value: string) => parts.push(`${key}=${encodeURIComponent(value)}`)
  if (insight !== undefined) add('insight', insight)
  if (output_tab === 'visualization') add('output_tab', output_tab)
  if (filters && Object.keys(filters).length > 0) add('filters', JSON.stringify(filters))
  if (q !== undefined && q !== '') add('q', q)
  const text = parts.join('&')
  return text.length <= LONGEST ? text : writeAddress({ ...(insight !== undefined && { insight }) })
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

export function readAddress(hash: string): Address {
  const found: Record<string, string> = {}
  for (const part of hash.replace(/^#/, '').split('&')) {
    const at = part.indexOf('=')
    if (at < 0) continue
    const value = part.slice(at + 1)
    try {
      found[part.slice(0, at)] = decodeURIComponent(value)
    } catch {
      // Somebody has written it by hand.
      found[part.slice(0, at)] = value
    }
  }
  let filters: unknown
  try {
    filters = JSON.parse(found.filters ?? 'null')
  } catch {
    filters = null
  }
  return {
    ...(found.q && { q: found.q }),
    ...(found.insight && { insight: found.insight }),
    ...(found.output_tab === 'visualization' && { output_tab: 'visualization' as const }),
    ...(isRecord(filters) && { filters }),
  }
}

/**
 * Keeps the address the same as the page, a moment after a change, and tells `onOpen` when somebody
 * comes with another one. Nothing in it is ever run by itself: a link can come from anyone.
 */
export function useAddress(teamId: number, now: Address, onOpen: (address: Address) => void) {
  const router = useRouter()
  // Its decoded form only says that something has changed. What is read is the raw one.
  const place = useRouterState({ select: ({ location }) => location.href })
  const written = useRef<string | null>(null)
  const open = useRef(onOpen)
  useEffect(() => {
    open.current = onOpen
  })
  useEffect(() => {
    const raw = router.history.location.hash.replace(/^#/, '')
    if (raw === written.current) return
    written.current = raw
    if (raw !== '') open.current(readAddress(takeArrival(router.history.location.pathname) ?? raw))
  }, [place, router])

  const wanted = writeAddress(now)
  useEffect(() => {
    const { pathname } = router.history.location
    const timer = setTimeout(() => {
      const { location } = router.history
      // Somebody may have left the page meanwhile.
      if (location.pathname !== pathname || (location.hash.replace(/^#/, '') === wanted && location.search === '')) return
      written.current = wanted
      void router.navigate({ to: '/project/$teamId/sql', params: { teamId }, search: {}, replace: true, resetScroll: false, hashScrollIntoView: false, ...(wanted !== '' && { hash: wanted }) })
    }, 400)
    return () => clearTimeout(timer)
  }, [wanted, place, router, teamId])
}
