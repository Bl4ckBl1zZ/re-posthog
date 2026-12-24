import { useSyncExternalStore } from 'react'

/**
 * Whether recorded pages may load pictures, fonts and stylesheets from other servers. They do, as in
 * PostHog, until somebody turns it off: those servers see the address of whoever watches. Kept in
 * this browser.
 */
const KEY = 'replay outside'
const listeners = new Set<() => void>()
let isOn: boolean | null = null

export function allowsOutside(): boolean {
  if (isOn === null) {
    try {
      isOn = localStorage.getItem(KEY) !== 'no'
    } catch {
      isOn = true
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
