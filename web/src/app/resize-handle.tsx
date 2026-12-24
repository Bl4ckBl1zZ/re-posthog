import { type KeyboardEvent, type PointerEvent, useRef } from 'react'

import { cx } from '@/lib/cx'

interface ResizeHandleProps {
  /** What it makes wider, for screen readers. */
  label: string
  /** The side of its box on which it stands. */
  side: 'left' | 'right'
  width: number
  min: number
  max: number
  onResize: (width: number) => void
  /** Pulled to less than half of `min`, or a double click. */
  onClose: () => void
}

/** The edge of the sidebar or the panel. Can be dragged, and moved with the arrow keys. */
export function ResizeHandle({ label, side, width, min, max, onResize, onClose }: ResizeHandleProps) {
  const start = useRef<{ x: number; width: number } | null>(null)
  const fit = (wanted: number) => Math.round(Math.min(max, Math.max(min, wanted)))
  const wider = side === 'right' ? 1 : -1

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return
    event.preventDefault()
    event.currentTarget.setPointerCapture(event.pointerId)
    start.current = { x: event.clientX, width }
  }
  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    if (!start.current) return
    const wanted = start.current.width + (event.clientX - start.current.x) * wider
    if (wanted < min * 0.65) {
      start.current = null
      onClose()
    } else onResize(fit(wanted))
  }
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.key === 'ArrowRight' ? 16 : event.key === 'ArrowLeft' ? -16 : undefined
    if (step === undefined && event.key !== 'Enter') return
    event.preventDefault()
    if (step === undefined) onClose()
    else onResize(fit(width + step * wider))
  }
  return (
    <div
      role="separator"
      tabIndex={0}
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={width}
      aria-valuemin={min}
      aria-valuemax={max}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={() => (start.current = null)}
      onPointerCancel={() => (start.current = null)}
      onDoubleClick={onClose}
      onKeyDown={onKeyDown}
      className={cx(
        'absolute inset-y-0 z-10 w-1.5 cursor-col-resize touch-none transition-colors hover:bg-accent focus-visible:bg-accent active:bg-accent',
        side === 'right' ? '-right-0.75' : '-left-0.75',
      )}
    />
  )
}
