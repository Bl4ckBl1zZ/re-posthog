import { ChevronRight } from 'lucide-react'
import { type ReactNode, useId, useState } from 'react'

import { Badge } from '@/components/badge'
import { Input } from '@/components/field'
import { cx } from '@/lib/cx'

import { type Access, accessIn, type ScopeGroup, searchScopes, withAccess } from './scopes'
import { Segmented } from './segmented'

const LEVELS: { value: Access; label: string }[] = [
  { value: 'none', label: 'No access' },
  { value: 'read', label: 'Read' },
  { value: 'write', label: 'Write' },
]

interface ScopePickerProps {
  groups: readonly ScopeGroup[]
  value: string[]
  onChange: (scopes: string[]) => void
  /** All that exist, if some objects cannot be both read and written. */
  only?: readonly string[]
  /** Without the areas, for a short list. */
  flat?: boolean
}

/** Access by object, in areas that open. An area that is closed sets all its objects at once. */
export function ScopePicker({ groups, value, onChange, only, flat = false }: ScopePickerProps) {
  const [search, setSearch] = useState('')
  const found = searchScopes(groups, search)
  const missing = (object: string) => (only ? (['read', 'write'] as const).filter((access) => !only.includes(`${object}:${access}`)) : [])
  const rows = (group: ScopeGroup) =>
    group.objects.map(({ object, label, note }) => (
      <div key={object} className="flex min-h-9 flex-wrap items-center justify-between gap-x-3 gap-y-1 py-0.5">
        <span className="min-w-0">
          <span className="font-medium">{label}</span>
          {note && <span className="block text-xs text-muted">{note}</span>}
        </span>
        <Segmented
          label={`Access to ${label}`}
          options={LEVELS}
          value={accessIn(value, object)}
          onChange={(access) => onChange(withAccess(value, [object], access))}
          disabled={missing(object)}
        />
      </div>
    ))
  return (
    <div>
      <Input type="search" aria-label="Search scopes" placeholder="Search scopes…" value={search} onValueChange={setSearch} />
      <div className={cx('mt-2', flat && 'max-h-[50vh] overflow-y-auto')}>
        {found.length === 0 && <p className="py-2 text-muted">No scopes match “{search}”</p>}
        {found.map((group) =>
          flat ? (
            <div key={group.label}>{rows(group)}</div>
          ) : (
            // A search opens every area, and clearing it closes them again.
            <Area key={`${group.label} ${search !== ''}`} group={group} value={value} onChange={onChange} startsOpen={search !== ''}>
              {rows(group)}
            </Area>
          ),
        )}
      </div>
    </div>
  )
}

const COUNTS = [
  ['none', undefined],
  ['read', 'success'],
  ['write', 'warning'],
] as const

interface AreaProps {
  group: ScopeGroup
  value: string[]
  onChange: (scopes: string[]) => void
  startsOpen: boolean
  children: ReactNode
}

function Area({ group, value, onChange, startsOpen, children }: AreaProps) {
  const [open, setOpen] = useState(startsOpen)
  const id = useId()
  const levels = group.objects.map(({ object }) => accessIn(value, object))
  const first = levels[0] ?? 'none'
  return (
    <div className="border-t border-line first:border-t-0">
      <div className="flex min-h-10 items-center gap-2 py-1">
        <button
          type="button"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen(!open)}
          className="flex min-w-0 flex-1 items-center gap-2 text-left font-semibold"
        >
          <ChevronRight size={14} aria-hidden className={cx('shrink-0 text-muted transition-transform', open && 'rotate-90')} />
          <span className="truncate">{group.label}</span>
        </button>
        <span className="flex items-center gap-1 max-sm:hidden">
          {COUNTS.map(([level, tone]) => {
            const count = levels.filter((one) => one === level).length
            return (
              count > 0 && (
                <Badge key={level} {...(tone && { tone })}>
                  {count} {level}
                </Badge>
              )
            )
          })}
        </span>
        {!open && (
          <Segmented
            label={`${group.label} access`}
            options={LEVELS}
            value={levels.every((level) => level === first) ? first : null}
            onChange={(access) =>
              onChange(
                withAccess(
                  value,
                  group.objects.map(({ object }) => object),
                  access,
                ),
              )
            }
          />
        )}
      </div>
      {open && (
        <div id={id} className="pb-2 pl-6">
          {children}
        </div>
      )}
    </div>
  )
}
