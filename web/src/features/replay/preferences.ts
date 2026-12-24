import { useSyncExternalStore } from 'react'

import type { Direction } from './queue'

/** How the time of a recording is written: from its start, or by a clock. */
export const CLOCKS = ['relative', 'utc', 'device'] as const
export type Clock = (typeof CLOCKS)[number]
export type HideViewed = 'mine' | 'anybody' | null

export const EVENT_KINDS = ['posthog', 'custom', 'pageview', 'autocapture', 'exceptions'] as const
export type EventKind = (typeof EVENT_KINDS)[number]
export const CONSOLE_KINDS = ['info', 'warn', 'error'] as const
export type ConsoleKind = (typeof CONSOLE_KINDS)[number]
export const NETWORK_KINDS = ['fetch', 'doc', 'js', 'css', 'img', 'other'] as const
export type NetworkKind = (typeof NETWORK_KINDS)[number]

/** What one person has chosen in this browser, for every recording and project. */
export interface Preferences {
  speed: number
  /** Leaves out the time in which nobody does anything. */
  skips: boolean
  /** Which recording follows at the end. */
  autoplay: Direction | null
  hideViewed: HideViewed
  isMuted: boolean
  /** The controls lie over the recording, and only show while the mouse is there. */
  floats: boolean
  /** In the list. */
  listClock: Clock
  /** In the player and the inspector. */
  clock: Clock
  isListOpen: boolean
  /** Pixels. */
  listWidth: number
  isPanelOpen: boolean
  overviewTab: 'session' | 'person' | 'device'
  /** Names of properties that are always in the overview. */
  pinned: string[]
  isDev: boolean
  dock: 'right' | 'bottom'
  /** Of the dock, pixels. */
  dockWidth: number
  dockHeight: number
  devTab: 'inspector' | 'network'
  events: EventKind[]
  console: ConsoleKind[]
  network: NetworkKind[]
  comments: boolean
  /** The inspector goes along with the player. */
  follows: boolean
}

const USUAL: Preferences = {
  speed: 1,
  skips: true,
  autoplay: 'older',
  hideViewed: null,
  isMuted: false,
  floats: false,
  listClock: 'relative',
  clock: 'relative',
  isListOpen: true,
  listWidth: 400,
  isPanelOpen: false,
  overviewTab: 'session',
  pinned: [],
  isDev: false,
  dock: 'right',
  dockWidth: 420,
  dockHeight: 320,
  devTab: 'inspector',
  events: [...EVENT_KINDS],
  console: ['warn', 'error'],
  network: [],
  comments: true,
  follows: true,
}

const KEY = 'replay preferences'
const listeners = new Set<() => void>()
let current: Preferences | null = null

/** Only what has the form that it should: another version may have written it. */
function read(): Preferences {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(KEY) ?? '{}')
    if (typeof stored !== 'object' || stored === null) return USUAL
    const fits = Object.entries(stored).filter(([name, value]) => {
      const usual = USUAL[name as keyof Preferences] as unknown
      if (name === 'autoplay') return value === null || value === 'older' || value === 'newer'
      if (name === 'hideViewed') return value === null || value === 'mine' || value === 'anybody'
      if (Array.isArray(usual)) return Array.isArray(value) && value.every((item) => typeof item === 'string')
      return usual !== undefined && typeof value === typeof usual
    })
    return { ...USUAL, ...(Object.fromEntries(fits) as Partial<Preferences>) }
  } catch {
    return USUAL
  }
}

export const preferences = (): Preferences => (current ??= read())

export function setPreferences(change: Partial<Preferences>) {
  current = { ...preferences(), ...change }
  try {
    localStorage.setItem(KEY, JSON.stringify(current))
  } catch {
    // It holds until the page is left.
  }
  for (const listener of listeners) listener()
}

/** For tests, which share the module. */
export function forgetPreferences() {
  current = null
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export const usePreferences = () => useSyncExternalStore(subscribe, preferences)

/** Adds or removes one of several choices. */
export const toggled = <Choice extends string>(list: readonly Choice[], choice: Choice): Choice[] =>
  list.includes(choice) ? list.filter((item) => item !== choice) : [...list, choice]
