import { Autocomplete } from '@base-ui/react/autocomplete'
import { Check, type LucideIcon } from 'lucide-react'
import { useState } from 'react'

import { POPUP_GROUP_LABEL, POPUP_ITEM } from './popup'

export interface SearchItem {
  /** Unique in the whole list. */
  value: string
  label: string
  /** Other words to find it by. */
  keywords?: string
  icon?: LucideIcon
  /** Has a check mark: the one that is in use. */
  current?: boolean
  run: () => void
}

export interface SearchGroup {
  value: string
  items: SearchItem[]
  /** The server has searched already, so all items fit. */
  found?: boolean
}

/** Every word that was typed must be in the name or the keywords. */
function matches({ label, keywords = '' }: SearchItem, search: string) {
  const text = `${label} ${keywords}`.toLowerCase()
  return search.toLowerCase().split(/\s+/).every((word) => text.includes(word))
}

interface SearchListProps {
  label: string
  groups: SearchGroup[]
  onRun: () => void
  /** Gets what is typed, for groups that come from the server. */
  onSearch?: (search: string) => void
  /** The groups of the server can still come. */
  isSearching?: boolean
}

/** A box to type in with a list of things to do below it. For a dialog or popover. */
export function SearchList({ label, groups, onRun, onSearch, isSearching = false }: SearchListProps) {
  const [search, setSearch] = useState('')
  const shown = groups
    .map((group) => ({ ...group, items: group.found ? group.items : group.items.filter((item) => matches(item, search.trim())) }))
    .filter((group) => group.items.length > 0)
  return (
    <Autocomplete.Root
      open
      inline
      items={shown}
      filter={null}
      value={search}
      onValueChange={(next) => {
        setSearch(next)
        onSearch?.(next)
      }}
      itemToStringValue={(item: SearchItem) => item.label}
      autoHighlight="always"
      keepHighlight
    >
      <Autocomplete.Input
        aria-label={label}
        placeholder={label}
        className="h-10 w-full shrink-0 border-b border-line bg-transparent px-3 outline-none pointer-coarse:text-[1rem]"
      />
      <Autocomplete.Empty>
        <p className="px-4 py-6 text-center text-muted">{isSearching ? 'Searching…' : `Nothing matches “${search}”.`}</p>
      </Autocomplete.Empty>
      <Autocomplete.List className="max-h-[min(24rem,60vh)] scroll-py-1 overflow-y-auto p-1 data-empty:p-0">
        {(group: SearchGroup) => (
          <Autocomplete.Group key={group.value} items={group.items}>
            <Autocomplete.GroupLabel className={POPUP_GROUP_LABEL}>{group.value}</Autocomplete.GroupLabel>
            <Autocomplete.Collection>
              {(item: SearchItem) => (
                <Autocomplete.Item
                  key={item.value}
                  value={item}
                  onClick={() => {
                    onRun()
                    item.run()
                  }}
                  className={POPUP_ITEM}
                >
                  {item.icon && <item.icon size={15} className="shrink-0 text-muted" aria-hidden />}
                  <span className="min-w-0 flex-1 truncate" title={item.label}>
                    {item.label}
                  </span>
                  {item.current && (
                    <>
                      <span className="sr-only">in use</span>
                      <Check size={14} className="shrink-0 text-accent" aria-hidden />
                    </>
                  )}
                </Autocomplete.Item>
              )}
            </Autocomplete.Collection>
          </Autocomplete.Group>
        )}
      </Autocomplete.List>
    </Autocomplete.Root>
  )
}
