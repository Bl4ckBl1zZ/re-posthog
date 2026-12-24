import { useCallback, useEffect, useRef, useState } from 'react'

const TYPING_ENDS = 250

/**
 * The text of a box to search in, whose value is in the address. Only what someone types is written there, once they stop for a
 * moment. What the address gets from elsewhere, such as from the memory of the list or by Back, goes into the box.
 *
 *     const [text, setText] = useSearchText(search.q, (q) => navigate({ search: (now) => ({ ...now, q }), replace: true }))
 */
export function useSearchText(value: string | undefined, write: (value: string | undefined) => void, ms = TYPING_ENDS): [string, (text: string) => void] {
  const current = value ?? ''
  // `written` is on its way to the address. Coming back from there, it must not replace what was typed since.
  const [state, setState] = useState<{ text: string; seen: string; written: string | null }>({ text: current, seen: current, written: null })
  let shown = state
  if (current !== state.seen) {
    shown = { text: current === state.written ? state.text : current, seen: current, written: null }
    setState(shown)
  }
  const latest = useRef({ text: shown.text, current, write })
  useEffect(() => {
    latest.current = { text: shown.text, current, write }
  })
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined)
  useEffect(() => () => clearTimeout(timer.current), [])

  const setText = useCallback(
    (text: string) => {
      setState((before) => ({ ...before, text }))
      clearTimeout(timer.current)
      timer.current = setTimeout(() => {
        const clean = text.trim()
        // The address may have brought another text meanwhile.
        if (latest.current.text !== text || latest.current.current === clean) return
        setState((before) => ({ ...before, written: clean }))
        latest.current.write(clean === '' ? undefined : clean)
      }, ms)
    },
    [ms],
  )
  return [shown.text, setText]
}
