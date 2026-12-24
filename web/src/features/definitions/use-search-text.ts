import { useEffect, useRef, useState } from 'react'

/**
 * The text of a search box whose value is in the address. It goes there once nobody has typed for a moment,
 * and it follows the address when that changes by itself: with Back, or when a list remembers its search.
 */
export function useSearchText(value: string | undefined, change: (value: string | undefined) => void) {
  const [text, setText] = useState(value ?? '')
  const known = useRef(value)
  const latest = useRef(change)
  useEffect(() => {
    latest.current = change
  })
  useEffect(() => {
    if (value === known.current) return
    known.current = value
    setText(value ?? '')
  }, [value])
  useEffect(() => {
    const timer = setTimeout(() => {
      const next = text.trim() || undefined
      if (next === known.current) return
      known.current = next
      latest.current(next)
    }, 250)
    return () => clearTimeout(timer)
  }, [text])
  return [text, setText] as const
}
