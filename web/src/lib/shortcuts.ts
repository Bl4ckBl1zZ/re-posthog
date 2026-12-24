import { useEffect, useRef, useSyncExternalStore } from 'react'

export interface Shortcut {
  /** `mod+n`, `shift+r`, `/`, or any number one after the other: `g then d`, `s then q then l`. */
  keys: string
  label: string
  group: string
  run: () => void
}

/** The last one is the innermost: a part of a page wins over the page, and that over the frame. */
let shortcuts: readonly Shortcut[] = []
const listeners = new Set<() => void>()
/** How long the next key may take. */
const PATIENCE = 1500
let started: { strokes: string[]; until: number } | null = null

const isMac = () => /Mac|iPhone|iPad/.test(navigator.userAgent)

function change(next: readonly Shortcut[]) {
  if (shortcuts.length === 0 && next.length > 0) window.addEventListener('keydown', onKeyDown)
  if (shortcuts.length > 0 && next.length === 0) window.removeEventListener('keydown', onKeyDown)
  shortcuts = next
  for (const listener of listeners) listener()
}

/** The same text for the same keys, in whatever order they are written. */
function normalize(stroke: string): string {
  const parts = stroke.toLowerCase().trim().split('+')
  // `+` itself, alone or as in `mod++`.
  const key = parts.at(-1) || '+'
  const held = ['mod', 'alt', 'shift'].filter((name) => parts.slice(0, -1).includes(name))
  return [...held, key].join('+')
}

const strokesOf = (keys: string) => keys.split(/\s+then\s+/i).map(normalize)

function strokeOf(event: KeyboardEvent): string {
  const key = event.key.toLowerCase()
  const isMod = isMac() ? event.metaKey : event.ctrlKey
  // Where `?` or `/` is depends on the keyboard. What counts is the character, not how it is typed.
  const isCharacter = key.length === 1 && !/[a-z0-9 ]/.test(key)
  return [isMod && 'mod', event.altKey && !isCharacter && 'alt', event.shiftKey && !isCharacter && 'shift', key].filter(Boolean).join('+')
}

/** Someone types, or uses a menu or list that takes letters itself. */
function isBusy(target: EventTarget | null): boolean {
  if (document.querySelector('[data-dialog]')) return true
  if (!(target instanceof Element)) return false
  if (target instanceof HTMLElement && target.isContentEditable) return true
  return target.closest('input:not([type=checkbox], [type=radio]), textarea, select, [contenteditable=true], [role=combobox], [role=menu], [role=listbox], [role=textbox]') !== null
}

function onKeyDown(event: KeyboardEvent) {
  if (event.defaultPrevented || event.repeat || event.isComposing) return
  if (['Shift', 'Control', 'Alt', 'Meta'].includes(event.key)) return
  if (isBusy(event.target)) {
    started = null
    return
  }
  // Control on a Mac, and the Windows key elsewhere, belong to the system.
  if (isMac() ? event.ctrlKey : event.metaKey) return
  const stroke = strokeOf(event)
  const strokes = [...(started && started.until > Date.now() ? started.strokes : []), stroke]
  started = null
  const newestFirst = shortcuts.toReversed().map((shortcut) => ({ shortcut, line: strokesOf(shortcut.keys).join(' ') }))
  // What was pressed before counts as long as it leads somewhere. Else the last keys begin anew.
  for (let from = 0; from < strokes.length; from += 1) {
    const line = strokes.slice(from).join(' ')
    const found = newestFirst.find((one) => one.line === line)
    if (found) {
      event.preventDefault()
      found.shortcut.run()
      return
    }
    if (newestFirst.some((one) => one.line.startsWith(`${line} `))) {
      started = { strokes: strokes.slice(from), until: Date.now() + PATIENCE }
      return
    }
  }
}

/**
 * Runs something by keys while the component is on the page. Off while someone types, or while a dialog is open.
 * Every shortcut is in the list that `?` opens.
 */
export function useShortcut(
  keys: string,
  label: string,
  run: () => void,
  { enabled = true, group = 'This page' }: { enabled?: boolean; group?: string } = {},
): void {
  const latest = useRef(run)
  useEffect(() => {
    latest.current = run
  })
  useEffect(() => {
    if (!enabled) return
    const shortcut: Shortcut = { keys, label, group, run: () => latest.current() }
    change([...shortcuts, shortcut])
    return () => change(shortcuts.filter((other) => other !== shortcut))
  }, [keys, label, group, enabled])
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

/** All that work now, by group. Of two with the same keys only the one that runs. */
export function useShortcuts(): Map<string, Shortcut[]> {
  const all = useSyncExternalStore(subscribe, () => shortcuts)
  const groups = new Map<string, Shortcut[]>()
  all.forEach((shortcut, index) => {
    const keys = strokesOf(shortcut.keys).join(' ')
    if (all.slice(index + 1).some((other) => strokesOf(other.keys).join(' ') === keys)) return
    groups.set(shortcut.group, [...(groups.get(shortcut.group) ?? []), shortcut])
  })
  return groups
}

const NAMES: Record<string, string> = { arrowleft: '←', arrowright: '→', arrowup: '↑', arrowdown: '↓', enter: 'Enter', escape: 'Esc', ' ': 'Space' }

/** The keys as they stand on the keyboard, one list for each stroke: `[['Ctrl', 'N']]`. */
export function showKeys(keys: string): string[][] {
  const held: Record<string, string> = isMac() ? { mod: '⌘', alt: '⌥', shift: '⇧' } : { mod: 'Ctrl', alt: 'Alt', shift: 'Shift' }
  return strokesOf(keys).map((stroke) => {
    const parts = stroke.split('+')
    const key = parts.at(-1) || '+'
    return [...parts.slice(0, -1).flatMap((name) => held[name] ?? []), NAMES[key] ?? (key.length === 1 ? key.toUpperCase() : key)]
  })
}
