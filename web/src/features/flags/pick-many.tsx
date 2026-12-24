import { ChevronsUpDown } from 'lucide-react'
import { useState } from 'react'

import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { Checkbox } from '@/components/switch'
import { cx } from '@/lib/cx'

interface PickManyProps<Value extends string | number> {
  /** Says what it filters: "Tags". */
  label: string
  /** While nothing is picked: "Any tags". */
  none: string
  options: readonly { value: Value; label: string }[]
  values: readonly Value[]
  onChange: (values: Value[]) => void
}

/** A filter with several answers, as small as a `Select`. */
export function PickMany<Value extends string | number>({ label, none, options, values, onChange }: PickManyProps<Value>) {
  const [search, setSearch] = useState('')
  const nameOf = (value: Value) => options.find((option) => option.value === value)?.label ?? String(value)
  // What is picked stays in the list, also when nothing has it any more.
  const all = [...options, ...values.filter((value) => !options.some((option) => option.value === value)).map((value) => ({ value, label: String(value) }))]
  const shown = all.filter((option) => option.label.toLowerCase().includes(search.trim().toLowerCase()))
  const [first] = values
  const text = first === undefined ? none : values.length === 1 ? nameOf(first) : `${values.length} selected`
  return (
    <Popover
      label={label}
      align="end"
      trigger={
        <button
          type="button"
          aria-label={`${label}: ${text}`}
          className={cx(
            'inline-flex h-8 max-w-48 shrink-0 items-center gap-2 rounded-md border border-control bg-surface px-2.5 text-left text-sm hover:border-muted',
            values.length === 0 && 'text-muted',
          )}
        >
          <span className="truncate">{text}</span>
          <ChevronsUpDown size={14} aria-hidden className="shrink-0 text-muted" />
        </button>
      }
    >
      <div className="flex w-64 flex-col gap-2 p-2">
        <Input type="search" aria-label={`Search ${label.toLowerCase()}`} placeholder="Search…" value={search} onValueChange={setSearch} />
        <div className="flex max-h-64 flex-col gap-1.5 overflow-y-auto px-1 py-0.5">
          {shown.map((option) => (
            <Checkbox
              key={option.value}
              label={option.label}
              checked={values.includes(option.value)}
              onChange={(checked) => onChange(checked ? [...values, option.value] : values.filter((value) => value !== option.value))}
            />
          ))}
          {shown.length === 0 && <p className="text-muted">Nothing found.</p>}
        </div>
        {values.length > 0 && (
          <button type="button" className="self-start rounded-sm px-1 text-xs text-accent hover:underline" onClick={() => onChange([])}>
            Clear
          </button>
        )}
      </div>
    </Popover>
  )
}
