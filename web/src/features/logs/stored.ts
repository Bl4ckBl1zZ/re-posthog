import { useCallback, useSyncExternalStore } from 'react'

import { useTeamId } from '@/app/session'

/** Choices that a browser keeps for each project: columns, pins, what is folded. */
const listeners = new Set<() => void>()

/** Used while the storage of the browser is full or forbidden, until the page is closed. */
const fallback = new Map<string, string>()

const readText = (key: string): string | null => {
  try {
    return localStorage.getItem(key) ?? fallback.get(key) ?? null
  } catch {
    return fallback.get(key) ?? null
  }
}

export function writeStored(teamId: number, name: string, value: unknown) {
  const key = keyOf(teamId, name)
  const text = JSON.stringify(value)
  try {
    localStorage.setItem(key, text)
    fallback.delete(key)
  } catch {
    fallback.set(key, text)
  }
  for (const listener of listeners) listener()
}

const keyOf = (teamId: number, name: string) => `logs-${teamId}-${name}`

export function readStored<T>(teamId: number, name: string, initial: T, isValid: (value: unknown) => value is T): T {
  return parse(readText(keyOf(teamId, name)), initial, isValid)
}

const parsed = new Map<string, unknown>()

/** The same text gives the same object, so that nothing is drawn again without a change. */
function parse<T>(text: string | null, initial: T, isValid: (value: unknown) => value is T): T {
  if (text === null) return initial
  if (!parsed.has(text)) {
    // A width that is dragged writes many texts.
    if (parsed.size > 200) parsed.clear()
    try {
      parsed.set(text, JSON.parse(text))
    } catch {
      return initial
    }
  }
  const value = parsed.get(text)
  return isValid(value) ? value : initial
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  window.addEventListener('storage', listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', listener)
  }
}

/** Like `useState`, but the value is kept in this browser. `initial` and `isValid` must stay the same. */
export function useStored<T>(name: string, initial: T, isValid: (value: unknown) => value is T): [T, (value: T) => void] {
  const teamId = useTeamId()
  const text = useSyncExternalStore(subscribe, () => readText(keyOf(teamId, name)))
  const change = useCallback((value: T) => writeStored(teamId, name, value), [teamId, name])
  return [parse(text, initial, isValid), change]
}

export const isFlag = (value: unknown): value is boolean => typeof value === 'boolean'
export const isNumber = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value)
export const isText = (value: unknown): value is string => typeof value === 'string'
export const isTexts = (value: unknown): value is string[] => Array.isArray(value) && value.every(isText)
