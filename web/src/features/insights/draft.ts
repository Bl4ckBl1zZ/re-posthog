import { useSyncExternalStore } from 'react'

import type { QueryNode } from '@/api/query'

/** A new insight that somebody left without saving. It stays in this browser, one for each project. */
export interface InsightDraft {
  query: QueryNode
  /** What somebody has called it already. */
  name?: string | undefined
  /** When it was changed last. */
  at: number
}

const keyOf = (teamId: number) => `insight-draft:${teamId}`
const listeners = new Set<() => void>()
const tell = () => listeners.forEach((listen) => listen())

function parse(text: string | null): InsightDraft | null {
  if (text === null) return null
  try {
    const value = JSON.parse(text) as Partial<InsightDraft> | null
    return typeof value?.query?.kind === 'string' && typeof value.at === 'number' ? (value as InsightDraft) : null
  } catch {
    return null
  }
}

const read = (teamId: number): string | null => {
  try {
    return localStorage.getItem(keyOf(teamId))
  } catch {
    // Some browsers forbid it. Then nothing is kept.
    return null
  }
}

export const readDraft = (teamId: number): InsightDraft | null => parse(read(teamId))

/** `null` forgets it. */
export function keepDraft(teamId: number, draft: InsightDraft | null): void {
  try {
    if (draft) localStorage.setItem(keyOf(teamId), JSON.stringify(draft))
    else localStorage.removeItem(keyOf(teamId))
  } catch {
    return
  }
  tell()
}

function subscribe(listen: () => void) {
  listeners.add(listen)
  // From other tabs.
  window.addEventListener('storage', listen)
  return () => {
    listeners.delete(listen)
    window.removeEventListener('storage', listen)
  }
}

export function useDraft(teamId: number): InsightDraft | null {
  return parse(useSyncExternalStore(subscribe, () => read(teamId)))
}
