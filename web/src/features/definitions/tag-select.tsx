import { ChevronDown, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { Checkbox } from '@/components/switch'

interface TagSelectProps {
  /** Every tag that can be chosen. `undefined` while they load. */
  tags: readonly string[] | undefined
  value: readonly string[]
  onChange: (value: string[]) => void
}

/** Filters a list by tags. What has one of them is shown. */
export function TagSelect({ tags, value, onChange }: TagSelectProps) {
  const [search, setSearch] = useState('')
  const text = search.trim().toLowerCase()
  // One that no thing has any more can still be in the address, and has to go away again.
  const all = [...new Set([...(tags ?? []), ...value])].toSorted((a, b) => a.localeCompare(b))
  const shown = all.filter((tag) => tag.toLowerCase().includes(text))
  const [first] = value
  return (
    <span className="inline-flex items-center">
      <Popover
        label="Tags"
        align="end"
        trigger={
          <Button aria-label={value.length === 0 ? 'Tags: any' : `Tags: ${value.join(', ')}`}>
            <span className="max-w-40 truncate">{first === undefined ? 'Any tags' : value.length === 1 ? first : `${value.length} tags`}</span>
            <ChevronDown size={14} className="text-muted" aria-hidden />
          </Button>
        }
      >
        <div className="flex w-64 flex-col gap-2 p-2">
          <Input type="search" aria-label="Search tags" placeholder="Search tags" value={search} onValueChange={setSearch} />
          <div className="flex max-h-64 flex-col gap-1.5 overflow-y-auto p-1">
            {shown.map((tag) => (
              <Checkbox
                key={tag}
                label={tag}
                checked={value.includes(tag)}
                onChange={(isOn) => onChange(isOn ? [...value, tag] : value.filter((other) => other !== tag))}
              />
            ))}
            {shown.length === 0 && <p className="text-muted">{tags === undefined ? 'Loading…' : all.length === 0 ? 'No tags yet' : 'No matching tags'}</p>}
          </div>
        </div>
      </Popover>
      {value.length > 0 && <IconButton size="sm" label="Clear tags" icon={<X size={14} aria-hidden />} onClick={() => onChange([])} />}
    </span>
  )
}
