import { useSyncExternalStore } from 'react'

import { api } from '@/api/client'

export type Theme = 'system' | 'light' | 'dark'

const KEY = 'theme'
const listeners = new Set<() => void>()

/** `public/theme.js` puts the stored choice on the root element before the first paint. */
function read(): Theme {
  const { theme } = document.documentElement.dataset
  return theme === 'light' || theme === 'dark' ? theme : 'system'
}

function apply(theme: Theme): void {
  if (theme === 'system') delete document.documentElement.dataset.theme
  else document.documentElement.dataset.theme = theme
  try {
    localStorage.setItem(KEY, theme)
  } catch {
    // Storage is blocked: the choice lasts until the page is closed.
  }
  for (const listener of listeners) listener()
}

/** For this browser, and for others in which this person has not chosen one yet. */
export function setTheme(theme: Theme): void {
  apply(theme)
  const saved = api.PATCH('/api/users/{user}/', { params: { path: { user: '@me' } }, body: { settings: { theme } as never } })
  // Here it works anyway.
  void saved.catch(() => undefined)
}

/** The choice from elsewhere, such as PostHog before the move, unless there is one in this browser. */
export function adoptTheme(theme: string | undefined): void {
  if (theme !== 'light' && theme !== 'dark') return
  try {
    if (localStorage.getItem(KEY) !== null) return
  } catch {
    return
  }
  apply(theme)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export const useTheme = (): Theme => useSyncExternalStore(subscribe, read)
