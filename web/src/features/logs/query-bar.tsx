import { History, Search, X } from 'lucide-react'
import { type KeyboardEvent, useEffect, useState } from 'react'

import { IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { POPUP_GROUP_LABEL } from '@/components/popup'

import type { LogsSearch } from './search'
import { useStored } from './stored'
import { summarize } from './summary'

/** Filters while people type, a moment after the last letter. Enter does it at once. */
export function SearchBox({
  label,
  placeholder,
  value,
  onChange,
  autoFocus = false,
}: {
  label: string
  placeholder: string
  value: string
  onChange: (value: string) => void
  autoFocus?: boolean
}) {
  const [text, setText] = useState(value)
  // What was last sent, and what last came. A new value that was not sent comes from somewhere else.
  const [sent, setSent] = useState(value)
  const [seen, setSeen] = useState(value)
  if (value !== seen) {
    setSeen(value)
    if (value !== sent) {
      setSent(value)
      setText(value)
    }
  }
  const send = () => {
    if (text === sent) return
    setSent(text)
    onChange(text)
  }
  useEffect(() => {
    if (text === sent) return
    const timer = setTimeout(send, 400)
    return () => clearTimeout(timer)
  })
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    // Then the letters are for the list.
    if (event.key === 'Enter' || event.key === 'Escape') {
      send()
      event.currentTarget.blur()
    }
  }
  return (
    <span className="relative block">
      <Search size={14} aria-hidden className="pointer-events-none absolute top-2 right-2.5 text-muted" />
      <Input type="search" aria-label={label} placeholder={placeholder} autoFocus={autoFocus} value={text} onValueChange={setText} onKeyDown={onKeyDown} />
    </span>
  )
}

type Filters = Pick<LogsSearch, 'q' | 'levels' | 'services' | 'filters' | 'session' | 'person'>
const isSearches = (value: unknown): value is Filters[] =>
  Array.isArray(value) && value.every((item: unknown) => typeof item === 'object' && item !== null && !Array.isArray(item))
const NONE: Filters[] = []
const MOST = 10

/** Filters that somebody has used for a few seconds, the last first. */
export function RecentFilters({ search, onPick }: { search: LogsSearch; onPick: (filters: Filters) => void }) {
  const [recent, setRecent] = useStored('recent', NONE, isSearches)
  const { q, levels, services, filters, session, person } = search
  const now = JSON.stringify({ q, levels, services, filters, session, person })
  useEffect(() => {
    if (now === '{}') return
    const timer = setTimeout(() => {
      const kept = recent.filter((one) => JSON.stringify(one) !== now)
      if (recent[0] === undefined || JSON.stringify(recent[0]) !== now) setRecent([JSON.parse(now) as Filters, ...kept].slice(0, MOST))
    }, 3000)
    return () => clearTimeout(timer)
  }, [now, recent, setRecent])
  if (recent.length === 0) return null
  return (
    <Menu align="end" trigger={<IconButton variant="secondary" label="Recent filters" icon={<History size={16} aria-hidden />} />}>
      <div role="presentation" className={POPUP_GROUP_LABEL}>
        Recent filters
      </div>
      {recent.map((one) => (
        <MenuItem
          key={JSON.stringify(one)}
          onSelect={() =>
            // Those that the entry does not have must go.
            onPick({ q: undefined, levels: undefined, services: undefined, filters: undefined, session: undefined, person: undefined, ...one })
          }
        >
          <span className="max-w-96 truncate">{summarize(one, 'UTC', false).join(' · ')}</span>
        </MenuItem>
      ))}
      <MenuSeparator />
      <MenuItem icon={<X size={14} aria-hidden />} onSelect={() => setRecent([])}>
        Clear history
      </MenuItem>
    </Menu>
  )
}
