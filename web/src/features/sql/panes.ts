import { type PointerEvent, useCallback, useState } from 'react'

/** Sizes and switches of the page. They are for this browser, and not only for one project. */
export function useStored(key: string, usual: boolean): [boolean, (value: boolean) => void]
export function useStored(key: string, usual: number): [number, (value: number) => void]
export function useStored(key: string, usual: number | boolean): [number | boolean, (value: never) => void] {
  const [value, setValue] = useState(() => {
    try {
      const stored: unknown = JSON.parse(localStorage.getItem(key) ?? 'null')
      return typeof stored === typeof usual ? (stored as typeof usual) : usual
    } catch {
      return usual
    }
  })
  const change = useCallback(
    (next: number | boolean) => {
      setValue(next)
      try {
        localStorage.setItem(key, JSON.stringify(next))
      } catch {
        // Then it is only for this visit.
      }
    },
    [key],
  )
  return [value, change]
}

/** For an edge that is dragged. `move` gets the place of the pointer in the window. */
export const startResize = (move: (place: { x: number; y: number }) => void) => (event: PointerEvent<HTMLElement>) => {
  event.preventDefault()
  const edge = event.currentTarget
  edge.setPointerCapture(event.pointerId)
  const follow = ({ clientX, clientY }: globalThis.PointerEvent) => move({ x: clientX, y: clientY })
  const end = () => {
    edge.removeEventListener('pointermove', follow)
    edge.removeEventListener('pointerup', end)
    edge.removeEventListener('pointercancel', end)
  }
  edge.addEventListener('pointermove', follow)
  edge.addEventListener('pointerup', end)
  edge.addEventListener('pointercancel', end)
}
