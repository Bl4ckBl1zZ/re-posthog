import { useSyncExternalStore } from 'react'

/** The dialogs that the whole frame shares. One at a time. */
export type Opened = 'palette' | 'projects' | 'organisations' | 'customize' | 'access' | 'invite' | 'new-project' | 'new-environment' | 'new-organisation'

let opened: Opened | null = null
const listeners = new Set<() => void>()

/** Opens one of them from anywhere, or closes it with null. */
export function openInFrame(next: Opened | null) {
  opened = next
  for (const listener of listeners) listener()
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}
export const useOpened = () => useSyncExternalStore(subscribe, () => opened)
export const getOpened = () => opened
