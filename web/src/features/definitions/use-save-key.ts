import { useEffect, useRef } from 'react'

import { useShortcut } from '@/lib/shortcuts'

/** Saves by key. A name that is still being typed counts, as it does when somebody clicks on Save. */
export function useSaveKey(save: () => void) {
  const latest = useRef(save)
  useEffect(() => {
    latest.current = save
  })
  useShortcut('mod+alt+s', 'Save', () => {
    // Leaving the box takes over what is in it. The page has to be drawn with it first.
    if (document.activeElement instanceof HTMLElement) document.activeElement.blur()
    setTimeout(() => latest.current())
  })
}
