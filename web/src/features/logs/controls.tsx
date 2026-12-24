import { type KeyboardEvent, type PointerEvent, type ReactNode, useRef } from 'react'

import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'

/** Small controls that the pages for logs and traces share. */

export interface SegmentOption<T extends string> {
  value: T
  label: string
  /** Why it cannot be chosen now. */
  disabledReason?: string | undefined
}

/** A few choices next to each other, one of them pressed. */
export function Segmented<T extends string>({
  label,
  options,
  value,
  onChange,
}: {
  label: string
  options: readonly SegmentOption<T>[]
  value: T
  onChange: (value: T) => void
}) {
  return (
    <div role="group" aria-label={label} className="inline-flex shrink-0 rounded-md border border-control bg-surface p-px">
      {options.map((option) => {
        const button = (
          <button
            key={option.value}
            type="button"
            aria-pressed={option.value === value}
            aria-disabled={option.disabledReason !== undefined || undefined}
            onClick={() => option.disabledReason === undefined && onChange(option.value)}
            className={cx(
              'h-6.5 rounded-sm px-2.5 text-xs font-medium',
              option.value === value ? 'bg-accent-soft text-accent' : 'text-muted hover:text-text',
              option.disabledReason !== undefined && 'cursor-not-allowed',
            )}
          >
            {option.label}
          </button>
        )
        return option.disabledReason === undefined ? (
          button
        ) : (
          <Tooltip key={option.value} content={option.disabledReason}>
            {button}
          </Tooltip>
        )
      })}
    </div>
  )
}

/**
 * The line between two parts that can be dragged. `size` is that of the part `side` of it. The arrow keys
 * move it too. `onChange` gets sizes that are not checked.
 */
export function ResizeHandle({
  label,
  size,
  min,
  max,
  side,
  onChange,
  className,
}: {
  label: string
  size: number
  min: number
  max: number
  side: 'left' | 'right'
  onChange: (size: number) => void
  className?: string
}) {
  const start = useRef<{ x: number; size: number } | null>(null)
  const sign = side === 'left' ? 1 : -1
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    event.preventDefault()
    event.stopPropagation()
    event.currentTarget.setPointerCapture(event.pointerId)
    start.current = { x: event.clientX, size }
  }
  const onPointerMove = (event: PointerEvent) => {
    if (start.current) onChange(start.current.size + (event.clientX - start.current.x) * sign)
  }
  const onKeyDown = (event: KeyboardEvent) => {
    const by = event.key === 'ArrowLeft' ? -16 : event.key === 'ArrowRight' ? 16 : 0
    if (by === 0) return
    event.preventDefault()
    event.stopPropagation()
    onChange(size + by * sign)
  }
  return (
    <div
      role="separator"
      aria-label={label}
      aria-orientation="vertical"
      aria-valuenow={Math.round(size)}
      aria-valuemin={min}
      aria-valuemax={Math.max(min, Math.round(max))}
      tabIndex={0}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={() => (start.current = null)}
      onPointerCancel={() => (start.current = null)}
      onKeyDown={onKeyDown}
      onClick={(event) => event.stopPropagation()}
      className={cx('w-1.5 shrink-0 cursor-col-resize touch-none hover:bg-accent-soft focus-visible:bg-accent-soft', className)}
    />
  )
}

/** Name and value in one small box. */
export function Fact({ name, children }: { name?: string; children: ReactNode }) {
  return (
    <span className="inline-flex h-5 max-w-full items-center gap-1 rounded-sm bg-sunken px-1.5 text-xs">
      {name !== undefined && <span className="shrink-0 text-muted">{name}</span>}
      <span className="truncate">{children}</span>
    </span>
  )
}

const TYPING = 'input, textarea, select, [contenteditable=true], [contenteditable=""], .cm-editor'
/** Keys belong to a box to type in, to a menu, or to a dialog that is open. */
export const isBusy = (target: EventTarget | null) =>
  document.querySelector('[data-dialog], [role=menu], [role=listbox]') !== null || (target instanceof Element && target.closest(TYPING) !== null)
