import { useSyncExternalStore } from 'react'

let current: { promise: Promise<void>; resolve: () => void } | null = null
const listeners = new Set<() => void>()

function set(next: typeof current) {
  current = next
  listeners.forEach((listener) => listener())
}

/** Shows one dialog for all requests that wait for it. The promise ends after signing in. */
export function askToSignIn(): Promise<void> {
  if (current) return current.promise
  let resolve = () => {}
  const promise = new Promise<void>((done) => (resolve = done))
  set({ promise, resolve })
  return promise
}

export function sessionIsBack() {
  current?.resolve()
  set(null)
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

export const useSessionEnded = () => useSyncExternalStore(subscribe, () => current !== null)
