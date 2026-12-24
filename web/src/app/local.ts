import { useSyncExternalStore } from 'react'

const listeners = new Set<() => void>()
const known = new Map<string, { text: string | null; value: unknown }>()

function read(key: string): string | null {
  try {
    return localStorage.getItem(key)
  } catch {
    // Storage is blocked: the choice lasts until the page is closed.
    return known.get(key)?.text ?? null
  }
}

function valueOf<T>(key: string, usual: T): T {
  const text = read(key)
  const before = known.get(key)
  // The same object as long as nothing has changed, or React would draw without an end.
  if (before && before.text === text) return before.value as T
  let value: unknown = usual
  try {
    const stored: unknown = text === null ? usual : JSON.parse(text)
    if (typeof stored === typeof usual && Array.isArray(stored) === Array.isArray(usual)) value = stored
  } catch {
    // Somebody has changed it by hand.
  }
  known.set(key, { text, value })
  return value as T
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  // Other tabs of this browser.
  window.addEventListener('storage', listener)
  return () => {
    listeners.delete(listener)
    window.removeEventListener('storage', listener)
  }
}

export interface Local<T> {
  get: () => T
  set: (next: T) => void
  use: () => T
}

/** A choice that this browser keeps, such as the width of the sidebar. All parts that show it change together. */
export function local<T extends string | number | boolean | unknown[]>(name: string, usual: T): Local<T> {
  const key = `shell.${name}`
  const get = () => valueOf(key, usual)
  return {
    get,
    set: (next) => {
      const text = JSON.stringify(next)
      known.set(key, { text, value: next })
      try {
        localStorage.setItem(key, text)
      } catch {
        // See `read`.
      }
      for (const listener of listeners) listener()
    },
    use: () => useSyncExternalStore(subscribe, get),
  }
}
