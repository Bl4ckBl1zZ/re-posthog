import { ChevronDown, ChevronRight } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

/** A property can hold thousands of entries. */
const AT_ONCE = 100

const isNested = (value: unknown): value is object => typeof value === 'object' && value !== null

/** An object or list that opens level by level. */
export function JsonView({ value, name, open: startsOpen = false }: { value: unknown; name?: string; open?: boolean }) {
  const [open, setOpen] = useState(startsOpen)
  const [shown, setShown] = useState(AT_ONCE)
  const label = name !== undefined && <span className="text-muted">{name}: </span>
  if (!isNested(value)) {
    return (
      <div className="pl-4.5 font-mono text-xs leading-5 wrap-anywhere">
        {label}
        <span className={cx(typeof value === 'string' ? 'text-success' : 'text-accent')}>{JSON.stringify(value) ?? 'undefined'}</span>
      </div>
    )
  }
  const entries = Object.entries(value) as [string, unknown][]
  const count = Array.isArray(value) ? `[ ${plural(entries.length, 'item')} ]` : `{ ${plural(entries.length, 'key')} }`
  const Icon = open ? ChevronDown : ChevronRight
  return (
    <div className="font-mono text-xs leading-5">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="inline-flex items-center gap-1 rounded-sm text-left hover:bg-sunken">
        <Icon size={14} aria-hidden className="shrink-0" />
        <span className="wrap-anywhere">
          {label}
          <span className="text-muted">{count}</span>
        </span>
      </button>
      {open && (
        <div className="ml-1.5 border-l border-line pl-2">
          {entries.slice(0, shown).map(([key, item]) => (
            <JsonView key={key} name={key} value={item} />
          ))}
          {entries.length > shown && (
            <Button size="sm" variant="ghost" onClick={() => setShown(shown + AT_ONCE)}>
              Show more
            </Button>
          )}
        </div>
      )}
    </div>
  )
}
