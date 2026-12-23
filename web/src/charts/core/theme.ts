import { useSyncExternalStore } from 'react'

import { MOST_COLORS, slotColor } from './slots'

/** Colours for canvas, which cannot use CSS variables. */
export interface Theme {
  series: string[]
  text: string
  muted: string
  surface: string
  grid: string
  axis: string
  font: string
  /** Textures on every series: the reader asked for more contrast. */
  textures: boolean
}

/*
 * Tailwind only writes theme variables that it finds in source files, and it does
 * not look in charts.css. Naming them here keeps the ones used there:
 * --color-text --color-muted --color-surface --color-line --color-accent --color-danger
 */

let version = 0
const listeners = new Set<() => void>()
const media = ['(prefers-color-scheme: dark)', '(prefers-contrast: more)', '(forced-colors: active)']

function changed() {
  version++
  listeners.forEach((listener) => listener())
}

let stop: (() => void) | undefined

function start(): () => void {
  const queries = media.map((query) => matchMedia(query))
  queries.forEach((query) => query.addEventListener('change', changed))
  // The app may switch theme with a class, a data attribute or a style on <html>.
  const observer = new MutationObserver(changed)
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'style', 'data-theme'] })
  return () => {
    queries.forEach((query) => query.removeEventListener('change', changed))
    observer.disconnect()
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  stop ??= start()
  return () => {
    listeners.delete(listener)
    if (!listeners.size) {
      stop?.()
      stop = undefined
    }
  }
}

/** Changes whenever colours may have changed. */
export function useThemeVersion(): number {
  return useSyncExternalStore(subscribe, () => version)
}

let cached: { version: number; scheme: string; theme: Theme } | undefined

export function readTheme(element: HTMLElement): Theme {
  const style = getComputedStyle(element)
  // A page may give its charts colours of their own, such as red for errors.
  const palette = Array.from({ length: MOST_COLORS }, (_, i) => style.getPropertyValue(`--chart-${i + 1}`)).join()
  const scheme = style.colorScheme + style.fontFamily + palette
  if (cached?.version === version && cached.scheme === scheme) return cached.theme
  // Only a real property resolves light-dark() to a colour.
  const probe = element.appendChild(document.createElement('span'))
  const read = (value: string) => {
    probe.style.color = value
    return getComputedStyle(probe).color
  }
  const color = (name: string) => read(`var(${name})`)
  const theme: Theme = {
    series: Array.from({ length: MOST_COLORS }, (_, i) => read(slotColor(i))),
    text: color('--color-text'),
    muted: color('--color-muted'),
    surface: color('--color-surface'),
    grid: color('--chart-grid'),
    axis: color('--chart-axis'),
    font: `12px ${style.fontFamily || 'sans-serif'}`,
    textures: media.slice(1).some((query) => matchMedia(query).matches),
  }
  probe.remove()
  cached = { version, scheme, theme }
  return theme
}
