import { type RefObject, useEffect, useRef } from 'react'

import { isDialogOpen } from '@/components/dialog'

const TYPING = 'textarea, select, [contenteditable=""], [contenteditable=true], input:not([type=range]):not([type=checkbox]):not([type=radio])'
const FLOATING = '[role=dialog], [role=alertdialog], [role=menu], [role=listbox]'

/** Whether a key is meant for the player and not for what has the focus. */
function isFree(event: KeyboardEvent, root: HTMLElement): boolean {
  const { target } = event
  const dialog = root.closest('[data-dialog]')
  if (dialog === null && isDialogOpen()) return false
  if (!(target instanceof Element)) return true
  if (target.closest(TYPING)) return false
  const floating = target.closest(FLOATING)
  if (floating && !floating.contains(root)) return false
  // Somebody who goes from button to button with the keyboard presses them with these. After a
  // click with the mouse, a button has the focus too, but they are for the player then.
  const isPress = event.key === ' ' || event.key === 'Enter'
  return !(isPress && target.closest('button, a, [role=tab], [role=checkbox], [role=switch]')?.matches(':focus-visible'))
}

/**
 * Keys of the player, by their name, `alt+` before those with Alt. They work wherever the focus is,
 * except where somebody types.
 */
export function useKeys(root: RefObject<HTMLElement | null>, keys: Record<string, (() => void) | undefined>) {
  const latest = useRef(keys)
  useEffect(() => {
    latest.current = keys
  })
  useEffect(() => {
    let taken: string | null = null
    const onDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.ctrlKey || event.metaKey || !root.current || !isFree(event, root.current)) return
      const name = event.key.length === 1 ? event.key.toLowerCase() : event.key
      const run = latest.current[event.altKey ? `alt+${name}` : name]
      if (!run) return
      event.preventDefault()
      taken = event.key
      run()
    }
    // Buttons are pressed when the key is let go.
    const onUp = (event: KeyboardEvent) => {
      if (event.key === taken) event.preventDefault()
      taken = null
    }
    window.addEventListener('keydown', onDown, true)
    window.addEventListener('keyup', onUp, true)
    return () => {
      window.removeEventListener('keydown', onDown, true)
      window.removeEventListener('keyup', onUp, true)
    }
  }, [root])
}
