import { useSyncExternalStore } from 'react'

/**
 * Whether recorded pages may load pictures and fonts from other servers. It is off until somebody
 * turns it on, since those servers learn from it who watches what. Kept in this browser.
 */
const KEY = 'replay outside'
const listeners = new Set<() => void>()
let isOn: boolean | null = null

export function allowsOutside(): boolean {
  if (isOn === null) {
    try {
      isOn = localStorage.getItem(KEY) === 'yes'
    } catch {
      isOn = false
    }
  }
  return isOn
}

export function setOutside(on: boolean) {
  isOn = on
  try {
    localStorage.setItem(KEY, on ? 'yes' : 'no')
  } catch {
    // It holds until the page is left.
  }
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export const useOutside = () => useSyncExternalStore(subscribe, allowsOutside)
