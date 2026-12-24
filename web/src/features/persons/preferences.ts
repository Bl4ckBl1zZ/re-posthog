import { useSyncExternalStore } from 'react'

/** Switches that hold for every list of properties, also after a reload. */
const KEYS = { sdk: 'hide-sdk-properties', empty: 'hide-empty-properties' } as const
type Kind = keyof typeof KEYS

const listeners = new Set<() => void>()
/** For browsers that keep nothing. */
const held = new Map<string, boolean>()

function read(kind: Kind): boolean {
  try {
    return localStorage.getItem(KEYS[kind]) === 'true'
  } catch {
    return held.get(kind) ?? false
  }
}

function write(kind: Kind, on: boolean) {
  held.set(kind, on)
  try {
    localStorage.setItem(KEYS[kind], String(on))
  } catch {
    // Then it holds until the page is closed.
  }
  listeners.forEach((listener) => listener())
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  window.addEventListener('storage', listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', listener)
  }
}

/** Whether properties of this kind are hidden, and how to change it. */
export function useHidden(kind: Kind): [hidden: boolean, change: (hidden: boolean) => void] {
  const hidden = useSyncExternalStore(subscribe, () => read(kind))
  return [hidden, (next) => write(kind, next)]
}
