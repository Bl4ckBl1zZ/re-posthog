import { Autocomplete } from '@base-ui/react/autocomplete'
import { useRouter } from '@tanstack/react-router'
import { Check, type LucideIcon } from 'lucide-react'
import { type MouseEvent, type ReactNode, useRef, useState } from 'react'

import { POPUP_GROUP_LABEL, POPUP_ITEM } from '@/components/popup'
import { cx } from '@/lib/cx'
import { reopen } from '@/lib/list-memory'

export interface BoxItem {
  /** Unique in the whole list. */
  value: string
  label: string
  /** Other words to find it by. */
  keywords?: string
  /** Small text at the right: what kind it is, or keys. */
  hint?: ReactNode
  icon?: LucideIcon
  /** Has a check mark: the one that is in use. */
  current?: boolean
  /** Its page. It can be opened in a new tab as well. */
  href?: string
  run?: () => void
  /** What the box holds after it was chosen. The list stays open. */
  typed?: string
}

export interface BoxGroup {
  value: string
  items: BoxItem[]
  /** Fits already, such as what the server has found. */
  found?: boolean
}

/** Every word that was typed must be in the name or the keywords. */
export function fits({ label, keywords = '' }: Pick<BoxItem, 'label' | 'keywords'>, search: string) {
  const text = `${label} ${keywords}`.toLowerCase()
  return search.toLowerCase().split(/\s+/).every((word) => text.includes(word))
}

const wantsNewTab = (event: Pick<MouseEvent, 'metaKey' | 'ctrlKey' | 'shiftKey'>) => event.metaKey || event.ctrlKey || event.shiftKey

interface SearchBoxProps {
  label: string
  typed: string
  onType: (typed: string) => void
  groups: BoxGroup[]
  /** What the items without `found` are compared with. The box itself, if missing. */
  text?: string
  onRun: () => void
  /** More can still come from the server. */
  isSearching?: boolean
  /** Below the list. */
  footer?: ReactNode
  /** In the empty box, instead of the label. */
  placeholder?: string | undefined
  /** Only the box, until something is typed. */
  isQuiet?: boolean
}

/**
 * A box to type in with a list of places and actions below it, for a dialog. Places are links: Ctrl+Enter, Ctrl+click
 * and the middle button open a new tab, and the list stays.
 */
export function SearchBox({ label, typed, onType, groups, text = typed, onRun, isSearching = false, footer, placeholder = label, isQuiet = false }: SearchBoxProps) {
  const router = useRouter()
  const highlighted = useRef<BoxItem | undefined>(undefined)
  const input = useRef<HTMLInputElement>(null)
  const words = text.trim()
  const isClosed = isQuiet && typed.trim() === ''
  const shown = (isClosed ? [] : groups)
    .map((group) => ({ ...group, items: group.found || words === '' ? group.items : group.items.filter((item) => fits(item, words)) }))
    .filter((group) => group.items.length > 0)

  const choose = (item: BoxItem) => {
    if (item.typed !== undefined) {
      onType(item.typed)
      input.current?.focus()
      return
    }
    onRun()
    item.run?.()
    if (item.href === undefined) return
    // A list that is open already keeps its filters.
    reopen(item.href)
    router.history.push(item.href)
  }
  return (
    <Autocomplete.Root
      open
      inline
      items={shown}
      filter={null}
      value={typed}
      onValueChange={(next, { reason }) => {
        // Choosing something does not put its name into the box.
        if (reason !== 'item-press') onType(next)
      }}
      itemToStringValue={(item: BoxItem) => item.label}
      onItemHighlighted={(item: BoxItem | undefined) => {
        highlighted.current = item
      }}
      autoHighlight="always"
      keepHighlight
    >
      <Autocomplete.Input
        ref={input}
        aria-label={label}
        placeholder={placeholder}
        onKeyDown={(event) => {
          const item = highlighted.current
          if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey) || item?.href === undefined) return
          // Otherwise it would be opened here as well.
          event.preventBaseUIHandler()
          event.preventDefault()
          window.open(item.href, '_blank', 'noopener')
        }}
        className={cx('h-11 w-full shrink-0 bg-transparent px-3 outline-none pointer-coarse:text-[1rem]', !isClosed && 'border-b border-line')}
      />
      <Autocomplete.Empty>
        {!isClosed && <p className="px-4 py-6 text-center text-muted">{isSearching ? 'Searching…' : `Nothing matches “${typed}”.`}</p>}
      </Autocomplete.Empty>
      <Autocomplete.List className="max-h-[min(28rem,60vh)] scroll-py-1 overflow-y-auto p-1 data-empty:p-0">
        {(group: BoxGroup) => (
          <Autocomplete.Group key={group.value} items={group.items}>
            <Autocomplete.GroupLabel className={POPUP_GROUP_LABEL}>{group.value}</Autocomplete.GroupLabel>
            <Autocomplete.Collection>
              {(item: BoxItem) => (
                <Autocomplete.Item
                  key={item.value}
                  value={item}
                  {...(item.href !== undefined && { render: <a href={item.href} tabIndex={-1} /> })}
                  onClick={(event) => {
                    event.preventBaseUIHandler()
                    // The browser opens the new tab.
                    if (item.href !== undefined && wantsNewTab(event)) return
                    event.preventDefault()
                    choose(item)
                  }}
                  className={POPUP_ITEM}
                >
                  {item.icon && <item.icon size={15} className="shrink-0 text-muted" aria-hidden />}
                  <span className="min-w-0 flex-1 truncate" title={item.label}>
                    {item.label}
                  </span>
                  {item.hint !== undefined && <span className="max-w-[40%] shrink-0 truncate text-xs text-muted">{item.hint}</span>}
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
      {!isClosed && footer}
    </Autocomplete.Root>
  )
}

/** The same, for a list that is there already. */
export function SearchBoxOf({ label, groups, onRun }: Pick<SearchBoxProps, 'label' | 'groups' | 'onRun'>) {
  const [typed, setTyped] = useState('')
  return <SearchBox label={label} typed={typed} onType={setTyped} groups={groups} onRun={onRun} />
}
