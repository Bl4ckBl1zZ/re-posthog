import { cx } from '@/lib/cx'

interface ResizeHandleProps {
  label: string
  /** Which way the part grows that is changed. */
  direction: 'left' | 'right' | 'up'
  size: number
  min: number
  max: () => number
  onChange: (size: number) => void
  /** Smaller than this, it is closed. */
  closesBelow?: number
  onClose?: () => void
}

/** The edge between two parts of a page. It is dragged, or moved with the arrow keys.. */
export function ResizeHandle({ label, direction, size, min, max, onChange, closesBelow = 0, onClose }: ResizeHandleProps) {
  const isVertical = direction === 'up'
  const set = (next: number) => onChange(Math.round(Math.min(Math.max(next, min), Math.max(min, max()))))
  return (
    <div
      role="separator"
      aria-label={label}
      aria-orientation={isVertical ? 'horizontal' : 'vertical'}
      aria-valuenow={size}
      aria-valuemin={min}
      tabIndex={0}
      className={cx(
        'group relative z-2 shrink-0 touch-none outline-none',
        isVertical ? 'h-2 w-full cursor-row-resize' : 'w-2 cursor-col-resize self-stretch',
      )}
      onPointerDown={(event) => {
        event.preventDefault()
        const handle = event.currentTarget
        const from = isVertical ? event.clientY : event.clientX
        // A frame under the pointer would take the events away.
        handle.setPointerCapture(event.pointerId)
        const move = (next: PointerEvent) => {
          const by = (isVertical ? next.clientY : next.clientX) - from
          const wanted = size + (direction === 'right' ? by : -by)
          if (onClose && wanted < closesBelow) {
            stop()
            onClose()
          } else set(wanted)
        }
        const stop = () => {
          handle.removeEventListener('pointermove', move)
          handle.removeEventListener('pointerup', stop)
          handle.removeEventListener('pointercancel', stop)
        }
        handle.addEventListener('pointermove', move)
        handle.addEventListener('pointerup', stop)
        handle.addEventListener('pointercancel', stop)
      }}
      onKeyDown={(event) => {
        const by = { ArrowRight: 16, ArrowLeft: -16, ArrowUp: isVertical ? 16 : 0, ArrowDown: isVertical ? -16 : 0 }[event.key]
        if (!by) return
        event.preventDefault()
        event.stopPropagation()
        set(size + (direction === 'left' ? -by : by))
      }}
    >
      <span
        aria-hidden
        className={cx(
          'absolute rounded-full bg-transparent transition-colors group-hover:bg-accent group-focus-visible:bg-accent',
          isVertical ? 'inset-x-0 top-1/2 h-0.5 -translate-y-1/2' : 'inset-y-0 left-1/2 w-0.5 -translate-x-1/2',
        )}
      />
    </div>
  )
}
