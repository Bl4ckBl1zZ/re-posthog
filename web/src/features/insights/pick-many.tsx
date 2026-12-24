import { ChevronDown } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { EmptyState, LoadingState } from '@/components/states'
import { Checkbox } from '@/components/switch'

interface PickManyProps {
  /** What is chosen from, such as "Tags". */
  label: string
  options: readonly { value: string; label: string }[] | undefined
  values: readonly string[]
  onChange: (values: string[]) => void
}

/** A button above a list that opens boxes to tick. It says what is ticked. */
export function PickMany({ label, options, values, onChange }: PickManyProps) {
  const [search, setSearch] = useState('')
  const words = search.trim().toLowerCase()
  const found = (options ?? []).filter((option) => option.label.toLowerCase().includes(words))
  const [first] = values
  const text = first === undefined ? label : values.length > 1 ? `${label}: ${values.length}` : `${label}: ${options?.find(({ value }) => value === first)?.label ?? first}`
  return (
    <Popover
      label={label}
      align="end"
      trigger={
        <Button aria-label={text}>
          <span className="max-w-48 truncate">{text}</span>
          <ChevronDown size={14} aria-hidden className="text-muted" />
        </Button>
      }
    >
      <div className="flex w-64 flex-col gap-2 p-2">
        <Input type="search" autoFocus aria-label={`Search ${label.toLowerCase()}`} placeholder="Search" value={search} onValueChange={setSearch} />
        <div className="flex max-h-72 flex-col gap-1 overflow-y-auto px-1">
          {options === undefined ? (
            <LoadingState />
          ) : found.length === 0 ? (
            <EmptyState title="Nothing found" />
          ) : (
            found.map(({ value, label: name }) => (
              <Checkbox key={value} label={name} checked={values.includes(value)} onChange={(on) => onChange(on ? [...values, value] : values.filter((other) => other !== value))} />
            ))
          )}
        </div>
        {values.length > 0 && (
          <div>
            <Button size="sm" variant="ghost" onClick={() => onChange([])}>
              Clear
            </Button>
          </div>
        )}
      </div>
    </Popover>
  )
}
