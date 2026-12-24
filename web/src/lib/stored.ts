import { useCallback, useMemo, useSyncExternalStore } from 'react'

/** What this browser remembers. Nothing here may throw: storage can be full, or forbidden. */
const listeners = new Set<() => void>()

function read(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    return null
  }
}

export function readStored(key: string): unknown {
  const text = read(key)
  if (text === null) return undefined
  try {
    return JSON.parse(text) as unknown
  } catch {
    return undefined
  }
}

/** `undefined` forgets it. */
export function writeStored(key: string, value: unknown) {
  try {
    if (value === undefined) localStorage.removeItem(key)
    else localStorage.setItem(key, JSON.stringify(value))
  } catch {
    // It works all the same, only not the next time.
  }
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  // Changed in another tab.
  window.addEventListener('storage', listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', listener)
  }
}

/**
 * A value that this browser keeps. `check` gives `undefined` for what the page cannot use, for example from an
 * older version. Define it outside of the component.
 */
export function useStored<Value>(key: string, check: (value: unknown) => Value | undefined, fallback: Value): [Value, (next: Value) => void] {
  const text = useSyncExternalStore(subscribe, () => read(key))
  const value = useMemo(() => {
    if (text === null) return undefined
    try {
      return check(JSON.parse(text) as unknown)
    } catch {
      return undefined
    }
  }, [text, check])
  const set = useCallback((next: Value) => writeStored(key, next), [key])
  return [value ?? fallback, set]
}

export const isBoolean = (value: unknown) => (typeof value === 'boolean' ? value : undefined)

/** The project in the address of the page, for parts that also work outside of one. */
export const projectInAddress = () => /^\/project\/(\d+)/.exec(window.location.pathname)?.[1] ?? '0'
