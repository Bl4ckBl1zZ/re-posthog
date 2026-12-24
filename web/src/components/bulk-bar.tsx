import type { ReactNode } from 'react'

import { plural } from '@/lib/format'

import { Button } from './button'

interface BulkBarProps {
  /** How many rows are ticked. The bar is only there while it is more than 0. */
  count: number
  onClear: () => void
  /** Buttons for what can be done with all of them. */
  children: ReactNode
}

/** Stands right above a list with boxes: how many are ticked, and what can be done with them. */
export function BulkBar({ count, onClear, children }: BulkBarProps) {
  if (count === 0) return null
  return (
    <div role="group" aria-label="Selected rows" className="flex min-h-9 flex-wrap items-center justify-end gap-2 px-1 py-1">
      <span role="status" className="text-muted">
        {plural(count, 'item')} selected
      </span>
      <Button size="sm" onClick={onClear}>
        Clear
      </Button>
      {children}
    </div>
  )
}
