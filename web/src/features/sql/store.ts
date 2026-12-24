import { useCallback, useEffect, useState } from 'react'

import { useMe } from '@/app/session'

import { type Draft, emptyDraft } from './node'

export type OutputTab = 'results' | 'visualization'

export interface SqlTab {
  id: string
  title: string
  draft: Draft
  /** The insight that it was opened from or saved as. */
  insight?: { short_id: string; name: string; description?: string }
  /** The draft as it was saved, to see changes. */
  saved?: string
  /** Where the insight goes when it is saved, and the page after it. */
  dashboard?: number
  /** Whether it shows the rows or the chart. The rows without it. */
  output?: OutputTab
}

export interface PastQuery {
  sql: string
  /** ISO time. */
  at: string
  /** Missing for a tab that was closed. */
  outcome?: 'done' | 'failed'
  rows?: number
}

const MAX_HISTORY = 100
/** Browsers keep about 5 MB for a whole site. */
const MAX_TEXT = 50_000

function read<T>(key: string, isValid: (value: unknown) => value is T): T | null {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? 'null')
    return isValid(value) ? value : null
  } catch {
    return null
  }
}

/** A full or forbidden storage must not stop anyone from working. */
function write(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value))
  } catch {
    // The tabs are still there until the page is closed.
  }
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)
const isTab = (value: unknown): value is SqlTab =>
  isRecord(value) && typeof value.id === 'string' && isRecord(value.draft) && typeof value.draft.sql === 'string'
const isPast = (value: unknown): value is PastQuery =>
  isRecord(value) && typeof value.sql === 'string' && typeof value.at === 'string'

interface Tabs {
  tabs: SqlTab[]
  active: string
}
const isTabs = (value: unknown): value is Tabs =>
  isRecord(value) && Array.isArray(value.tabs) && value.tabs.length > 0 && value.tabs.every(isTab)

export function newTab(tabs: readonly SqlTab[], draft: Draft = emptyDraft(), more: Partial<SqlTab> = {}): SqlTab {
  const numbers = tabs.map(({ title }) => Number(/^Query (\d+)$/.exec(title)?.[1] ?? 0))
  return { id: crypto.randomUUID?.() ?? `${Date.now()}-${Math.random()}`, title: `Query ${Math.max(0, ...numbers) + 1}`, draft, ...more }
}

export const isUnnamed = (title: string) => /^Query \d+$/.test(title)

/** A tab that goes on without its insight, with the same text. */
export const withoutInsight = (tab: SqlTab, tabs: readonly SqlTab[]): SqlTab => ({ id: tab.id, title: newTab(tabs).title, draft: tab.draft })

/** What is compared to see whether an insight has changes. */
export const fingerprint = ({ sql, filters, values, display, chart }: Draft) =>
  JSON.stringify([sql, filters, values, display, chart])
/** The draft as it was when the insight was saved or opened. */
export function savedDraft({ saved, draft }: SqlTab): Draft | null {
  if (saved === undefined) return null
  const [sql, filters, values, display, chart] = JSON.parse(saved) as [Draft['sql'], Draft['filters'], Draft['values'], Draft['display'], Draft['chart']]
  return { sql, filters, values, display, chart, ...(draft.base && { base: draft.base }) }
}
export const isChanged = ({ insight, saved, draft }: SqlTab) => insight !== undefined && saved !== fingerprint(draft)

const createTabs = (): Tabs => {
  const tab = newTab([])
  return { tabs: [tab], active: tab.id }
}

/** Parts that an older version of the app did not write yet get their defaults. */
const complete = (tab: SqlTab): SqlTab => ({ ...tab, draft: { ...emptyDraft(), ...tab.draft } })

/**
 * The open tabs of one person in one project. They stay in this browser, as unfinished text is
 * nobody else's business.
 */
export function useSqlTabs(teamId: number) {
  const { uuid } = useMe()
  const key = `sql-tabs:${uuid}:${teamId}`
  const [state, setState] = useState<Tabs>(() => {
    const stored = read(key, isTabs)
    return stored ? { ...stored, tabs: stored.tabs.map(complete) } : createTabs()
  })
  useEffect(() => {
    // Not with every letter.
    const timer = setTimeout(() => write(key, state), 300)
    const now = () => write(key, state)
    window.addEventListener('pagehide', now)
    return () => {
      clearTimeout(timer)
      window.removeEventListener('pagehide', now)
      now()
    }
  }, [key, state])

  const active = state.tabs.find(({ id }) => id === state.active) ?? state.tabs[0]
  if (!active) throw new Error('There is always a tab.')
  const change = useCallback(
    (id: string, edit: (tab: SqlTab) => SqlTab) =>
      setState((before) => ({ ...before, tabs: before.tabs.map((tab) => (tab.id === id ? edit(tab) : tab)) })),
    [],
  )
  return {
    tabs: state.tabs,
    active,
    select: useCallback((id: string) => setState((before) => ({ ...before, active: id })), []),
    change,
    changeDraft: useCallback(
      (id: string, draft: Partial<Draft>) => change(id, (tab) => ({ ...tab, draft: { ...tab.draft, ...draft } })),
      [change],
    ),
    /** Goes to a tab with the same content, if there is one. An empty tab is used again. */
    open: useCallback((draft: Draft, more: Partial<SqlTab> = {}) => {
      setState((before) => {
        const same = before.tabs.find((tab) =>
          more.insight ? tab.insight?.short_id === more.insight.short_id : draft.sql !== '' && tab.draft.sql === draft.sql,
        )
        if (same) return { ...before, active: same.id }
        const isUnused = ({ id, draft: { sql }, insight }: SqlTab) => id === before.active && sql.trim() === '' && !insight
        const tabs = draft.sql === '' ? before.tabs : before.tabs.filter((other) => !isUnused(other))
        const tab = newTab(tabs, draft, more)
        return { tabs: [...tabs, tab], active: tab.id }
      })
    }, []),
    /** An empty tab, for a link that asks for one. If the open one is empty, it is used. */
    openEmpty: useCallback(() => {
      setState((before) => {
        const current = before.tabs.find(({ id }) => id === before.active)
        if (current && !current.insight && current.draft.sql.trim() === '') return before
        const tab = newTab(before.tabs)
        return { tabs: [...before.tabs, tab], active: tab.id }
      })
    }, []),
    close: useCallback((id: string) => {
      setState((before) => {
        const index = before.tabs.findIndex((tab) => tab.id === id)
        const tabs = before.tabs.filter((tab) => tab.id !== id)
        if (tabs.length === 0) return createTabs()
        const next = tabs[Math.min(index, tabs.length - 1)]?.id ?? ''
        return { tabs, active: before.active === id ? next : before.active }
      })
    }, []),
  }
}

/** The last queries of one person in one project, newest first. Kept in this browser. */
export function useHistory(teamId: number) {
  const { uuid } = useMe()
  const key = `sql-history:${uuid}:${teamId}`
  const isList = (value: unknown): value is PastQuery[] => Array.isArray(value) && value.every(isPast)
  const [entries, setEntries] = useState<PastQuery[]>(() => read(key, isList) ?? [])
  const add = useCallback(
    (entry: PastQuery) => {
      if (entry.sql.trim() === '' || entry.sql.length > MAX_TEXT) return
      setEntries((before) => {
        const known = before.find(({ sql }) => sql === entry.sql)
        // Closing a tab says nothing new about a query that ran.
        const next = entry.outcome || !known ? entry : known
        const list = [next, ...before.filter(({ sql }) => sql !== entry.sql)].slice(0, MAX_HISTORY)
        write(key, list)
        return list
      })
    },
    [key],
  )
  const clear = useCallback(() => {
    write(key, [])
    setEntries([])
  }, [key])
  return { entries, add, clear }
}
