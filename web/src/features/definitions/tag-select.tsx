import { ChevronDown, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { Checkbox } from '@/components/switch'

export interface Choice {
  value: string
  label: string
}

interface ChoiceSelectProps {
  /** What is chosen, such as `Tags`. */
  name: string
  /** On the button while nothing is chosen: "Any tags". */
  any: string
  /** How many are chosen: "2 tags". */
  many: (count: number) => string
  /** `undefined` while they load. */
  options: readonly Choice[] | undefined
  value: readonly string[]
  onChange: (value: string[]) => void
}

/** Filters a list by some of many. What has one of them is shown. */
export function ChoiceSelect({ name, any, many, options, value, onChange }: ChoiceSelectProps) {
  const [search, setSearch] = useState('')
  const text = search.trim().toLowerCase()
  const known = options ?? []
  // One that no thing has any more can still be in the address, and has to go away again.
  const lost = value.filter((one) => !known.some((option) => option.value === one)).map((one) => ({ value: one, label: one }))
  const all = [...known, ...lost].toSorted((a, b) => a.label.localeCompare(b.label))
  const shown = all.filter(({ label }) => label.toLowerCase().includes(text))
  const chosen = all.filter((option) => value.includes(option.value))
  const [first] = chosen
  const what = name.toLowerCase()
  const names = chosen.map(({ label }) => label).join(', ')
  const shows = first === undefined ? any : chosen.length === 1 ? first.label : many(chosen.length)
  return (
    <span className="inline-flex items-center">
      <Popover
        label={name}
        align="end"
        trigger={
          <Button aria-label={chosen.length > 1 ? `${name}: ${shows} (${names})` : `${name}: ${shows}`}>
            <span className="max-w-40 truncate">{shows}</span>
            <ChevronDown size={14} className="text-muted" aria-hidden />
          </Button>
        }
      >
        <div className="flex w-64 flex-col gap-2 p-2">
          <Input type="search" aria-label={`Search ${what}`} placeholder={`Search ${what}`} value={search} onValueChange={setSearch} />
          <div className="flex max-h-64 flex-col gap-1.5 overflow-y-auto p-1">
            {shown.map((option) => (
              <Checkbox
                key={option.value}
                label={option.label}
                checked={value.includes(option.value)}
                onChange={(isOn) => onChange(isOn ? [...value, option.value] : value.filter((other) => other !== option.value))}
              />
            ))}
            {shown.length === 0 && <p className="text-muted">{options === undefined ? 'Loading…' : all.length === 0 ? `No ${what} yet` : 'Nothing found'}</p>}
          </div>
        </div>
      </Popover>
      {value.length > 0 && <IconButton size="sm" label={`Clear ${what}`} icon={<X size={14} aria-hidden />} onClick={() => onChange([])} />}
    </span>
  )
}

interface TagSelectProps {
  tags: readonly string[] | undefined
  value: readonly string[]
  onChange: (value: string[]) => void
}

export const TagSelect = ({ tags, value, onChange }: TagSelectProps) => (
  <ChoiceSelect
    name="Tags"
    any="Any tags"
    many={(count) => `${count} tags`}
    options={tags?.map((tag) => ({ value: tag, label: tag }))}
    value={value}
    onChange={onChange}
  />
)
