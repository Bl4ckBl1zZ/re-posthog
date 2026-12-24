import { useIsFetching } from '@tanstack/react-query'
import { ChevronDown, PanelLeftClose, PanelLeftOpen, Pin, PinOff } from 'lucide-react'
import {
  createContext,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useCallback,
  useContext,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from 'react'

import { cx } from '@/lib/cx'
import { isBoolean, useStored } from '@/lib/stored'
import { useSettled } from '@/lib/use-settled'

import { AutoLoad } from '../auto-load'
import { Button, IconButton } from '../button'
import { TextArea, TYPING } from '../field'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '../menu'
import { useGroupTypes } from '../property-filter/api'
import { EntryCard } from './card'
import { isSlow, labelOf, toEntry, useEntries, useKept } from './data'
import { type Accept, categoriesOf, type Category, type Entry, entryId, searchLabel, type TaxonomicGroup, type TaxonomicItem, toTest } from './groups'

/** How many of each group stand in the list of all groups. */
const TOP = 10
const TOP_RECENT = 5
const ALL = 'all'
const RECENT = 'recent'
const PINNED = 'pinned'

interface TaxonomicPanelProps {
  teamId: number
  groups: readonly TaxonomicGroup[]
  value?: TaxonomicItem | undefined
  onPick: (entry: Entry) => void
  eventNames?: readonly string[]
  /** What the box to search in says. */
  placeholder?: string | undefined
  /** Stand before everything else, such as "All events". */
  top?: readonly Entry[]
  /** Makes something to pick out of a text that was not found. */
  custom?: (text: string) => Entry
  /** Leaves out what cannot be used here. */
  accept?: Accept
  inputRef?: RefObject<HTMLInputElement | null>
}

interface ListState {
  base: string
  active: string | null
  value: string | null
  point: (id: string) => void
  pick: (entry: Entry) => void
  know: (id: string, entry: Entry | null) => void
  /** After the options have changed: something has to be marked for Enter. */
  sync: () => void
  isPinned: (item: TaxonomicItem) => boolean
  togglePin: (item: TaxonomicItem) => void
}
const List = createContext<ListState | null>(null)
function useList(): ListState {
  const list = useContext(List)
  if (!list) throw new Error('Options are only for the list of a picker.')
  return list
}

/** The inside of a picker: search over all groups, the groups themselves, what was picked lately and what is pinned. */
export function TaxonomicPanel({
  teamId,
  groups,
  value,
  onPick,
  eventNames = [],
  placeholder,
  top = [],
  custom,
  accept: limit,
  inputRef,
}: TaxonomicPanelProps) {
  const base = useId()
  const accept = toTest(limit)
  const groupTypes = useGroupTypes(teamId)
  const categories = useMemo(() => categoriesOf(groups, groupTypes.data ?? []), [groups, groupTypes.data])
  const { recent, pinned, isPinned, remember, togglePin } = useKept(teamId)
  const [isDocked, setDocked] = useStored(`taxonomic-docked:${teamId}`, isBoolean, false)
  const [typed, setTyped] = useState('')
  const settled = useSettled(typed.trim())
  const isSingle = groups.length === 1 && categories.length <= 1
  const [open, setOpen] = useState<string>(ALL)
  const category = isSingle ? categories[0] : categories.find(({ id }) => id === open)

  const fits = (item: TaxonomicItem) => groups.includes(item.group) && accept(item)
  const toKept = (items: TaxonomicItem[]) =>
    items.filter(fits).map((item) => toEntry(item, labelOf(item))).filter(({ label, item }) => matches(typed, label, item))
  const kept = { recent: toKept(recent), pinned: toKept(pinned) }

  const list = useRef<HTMLDivElement>(null)
  const known = useRef(new Map<string, Entry | null>())
  const hasMoved = useRef(false)
  const [active, setActive] = useState<string | null>(null)
  const options = () => [...(list.current?.querySelectorAll('[role=option]') ?? [])]
  const sync = useCallback(() => {
    const all = [...(list.current?.querySelectorAll('[role=option]') ?? [])]
    setActive((before) => {
      if (hasMoved.current && all.some(({ id }) => id === before)) return before
      // At the start it is what is chosen now, and later the first that fits.
      return (all.find((option) => option.getAttribute('aria-selected') === 'true') ?? all[0])?.id ?? null
    })
  }, [])
  useEffect(sync, [sync, typed, open])

  const state: ListState = {
    base,
    active,
    value: value ? entryId(value) : null,
    point: (id) => {
      hasMoved.current = true
      setActive(id)
    },
    pick: (entry) => {
      // What someone writes by hand may be a typing error, and "all events" is always on top.
      if (entry.item.group !== 'sql' && entry.item.value !== '' && !entry.id.startsWith('custom ')) remember(entry.item)
      onPick(entry)
    },
    know: useCallback((id: string, entry: Entry | null) => {
      if (entry) known.current.set(id, entry)
      else known.current.delete(id)
    }, []),
    sync,
    isPinned,
    togglePin,
  }

  const show = (id: string) => {
    hasMoved.current = false
    setOpen(id)
    if (list.current) list.current.scrollTop = 0
    // After the menu of the categories has closed, which takes the focus back.
    setTimeout(() => inputRef?.current?.focus(), 0)
  }
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Enter') {
      // Never sends a form that the picker stands in.
      event.preventDefault()
      const option = options().find(({ id }) => id === active)
      if (option instanceof HTMLElement) option.click()
      return
    }
    const all = options()
    const at = all.findIndex(({ id }) => id === active)
    const steps: Record<string, number | undefined> = { ArrowDown: at + 1, ArrowUp: at - 1, PageDown: at + 10, PageUp: at - 10 }
    const to = steps[event.key]
    if (to === undefined || all.length === 0) return
    event.preventDefault()
    const isPage = event.key.startsWith('Page')
    const next = all[isPage ? Math.min(all.length - 1, Math.max(0, to)) : (to + all.length) % all.length]
    if (!next) return
    hasMoved.current = true
    setActive(next.id)
    next.scrollIntoView?.({ block: 'nearest' })
  }

  const asked = { search: settled, eventNames }
  const tabs = [
    { id: ALL, title: 'All' },
    { id: RECENT, title: 'Recent' },
    { id: PINNED, title: 'Pinned' },
    ...categories,
  ]
  const title = tabs.find(({ id }) => id === open)?.title ?? 'All'
  const shownTop = top.filter(({ label, item }) => matches(typed, label, item))
  // Without a search they stand on top, so not a second time in their own group.
  const onTop = typed.trim() === '' ? [...kept.pinned, ...kept.recent.filter(({ id }) => !kept.pinned.some((other) => other.id === id)).slice(0, TOP_RECENT)] : []
  const hidden = new Set(onTop.map(({ id }) => id))
  const activeEntry = active === null ? null : known.current.get(active)

  let content: ReactNode
  if (category) {
    content = (
      <>
        {shownTop.length > 0 && isSingle && <Options title="" entries={shownTop} />}
        {category.group === 'sql' ? (
          <SqlEditor value={value?.group === 'sql' ? String(value.value) : ''} onPick={(entry) => state.pick(entry)} />
        ) : (
          <Section key={category.id} teamId={teamId} category={category} {...asked} typed={typed} accept={accept} custom={custom} titled={!isSingle} />
        )}
      </>
    )
  } else if (open === RECENT || open === PINNED) {
    const entries = open === RECENT ? kept.recent : kept.pinned
    content =
      entries.length > 0 ? (
        <Options title={title} entries={entries} />
      ) : (
        <Empty>
          {typed.trim() !== '' ? 'Nothing found.' : open === RECENT ? 'What you pick is listed here the next time.' : 'Pin what you need often with the pin at its end.'}
        </Empty>
      )
  } else {
    content = (
      <>
        {shownTop.length > 0 && <Options title="" entries={shownTop} />}
        {typed.trim() === '' && (
          <>
            <Options title="Pinned" entries={kept.pinned} />
            <Options title="Recent" entries={onTop.slice(kept.pinned.length)} />
          </>
        )}
        <All teamId={teamId}>
          {categories.map((each) => (
            <Section
              key={each.id}
              teamId={teamId}
              category={each}
              {...asked}
              typed={typed}
              accept={accept}
              custom={each.group === 'events' ? custom : undefined}
              hidden={hidden}
              onShowAll={() => show(each.id)}
              titled
            />
          ))}
        </All>
      </>
    )
  }

  return (
    <div className={cx('relative flex max-w-(--available-width) flex-col', isSingle ? 'w-88' : 'w-[40.625rem]')}>
      <div className="flex h-9 shrink-0 items-stretch border-b border-line">
        <input
          ref={inputRef}
          type="text"
          role="combobox"
          aria-label={placeholder ?? searchLabel(groups)}
          aria-expanded
          aria-controls={`${base}-list`}
          aria-autocomplete="list"
          aria-activedescendant={active ?? undefined}
          autoComplete="off"
          spellCheck={false}
          placeholder={placeholder ?? searchLabel(groups)}
          value={typed}
          onChange={(event) => {
            hasMoved.current = false
            setTyped(event.target.value)
          }}
          onKeyDown={onKeyDown}
          className={cx('min-w-0 flex-1 bg-transparent px-3 outline-none', TYPING)}
        />
        {!isSingle && (
          <span className={cx('flex border-l border-line', isDocked && 'sm:hidden')}>
            <Menu
              align="end"
              trigger={
                <button
                  type="button"
                  aria-label={`Category: ${title}`}
                  className="flex min-w-32 items-center justify-between gap-1 px-2.5 text-xs font-medium text-muted hover:bg-sunken hover:text-text"
                >
                  <span className="truncate">{title}</span>
                  <ChevronDown size={14} aria-hidden />
                </button>
              }
            >
              <MenuChoice label="Categories" value={open} options={tabs.map(({ id, title: label }) => ({ value: id, label }))} onChange={show} />
              <MenuSeparator />
              <MenuItem icon={<PanelLeftOpen size={14} aria-hidden />} onSelect={() => setDocked(true)}>
                Dock categories
              </MenuItem>
            </Menu>
          </span>
        )}
      </div>
      <List value={state}>
        <div className="flex h-80 min-h-0">
          {!isSingle && isDocked && (
            <div className="hidden w-44 shrink-0 flex-col gap-px overflow-y-auto border-r border-line p-1 sm:flex">
              <div className="flex items-center justify-between pl-2 text-xs font-medium text-muted">
                Categories
                <IconButton size="sm" label="Undock categories" icon={<PanelLeftClose size={14} aria-hidden />} onClick={() => setDocked(false)} />
              </div>
              {tabs.map(({ id, title: label }) => (
                <button
                  key={id}
                  type="button"
                  aria-pressed={id === open}
                  onClick={() => show(id)}
                  className={cx('min-h-7 shrink-0 truncate rounded-sm px-2 text-left text-xs', id === open ? 'bg-accent-soft font-medium text-accent' : 'hover:bg-sunken')}
                >
                  {label}
                </button>
              ))}
            </div>
          )}
          <div ref={list} id={`${base}-list`} {...(category?.group !== 'sql' && { role: 'listbox', 'aria-label': title })} tabIndex={-1} className="min-w-0 flex-1 overflow-y-auto overscroll-contain p-1 outline-none">
            {content}
          </div>
        </div>
      </List>
      {activeEntry && (
        <EntryCard key={activeEntry.id} teamId={teamId} entry={activeEntry} isPinned={isPinned(activeEntry.item)} onPin={() => togglePin(activeEntry.item)} />
      )}
    </div>
  )
}

const matches = (typed: string, label: string, item: TaxonomicItem) => {
  const text = `${label} ${item.name} ${item.value}`.toLowerCase()
  return typed.toLowerCase().split(/\s+/).every((word) => text.includes(word))
}

/** Says that nothing was found only once, not in each group. */
function All({ teamId, children }: { teamId: number; children: ReactNode }) {
  const isLoading = useIsFetching({ queryKey: ['taxonomic', teamId] }) > 0
  return (
    <>
      {children}
      <div className="hidden px-3 py-6 text-center text-muted only:block">{isLoading ? 'Loading…' : 'Nothing found.'}</div>
    </>
  )
}

const Empty = ({ children }: { children: ReactNode }) => <div className="px-3 py-6 text-center text-muted">{children}</div>

interface SectionProps {
  teamId: number
  category: Category
  search: string
  eventNames: readonly string[]
  typed: string
  accept: (item: TaxonomicItem) => boolean
  custom?: ((text: string) => Entry) | undefined
  /** Those that stand somewhere else already. */
  hidden?: ReadonlySet<string>
  /** Only the first few are shown, and this leads to the others. */
  onShowAll?: () => void
  titled?: boolean
}

function Section({ teamId, category, search, eventNames, typed, accept, custom, hidden, onShowAll, titled = false }: SectionProps) {
  const [showUnseen, setShowUnseen] = useState(false)
  const isEnabled = !onShowAll || !isSlow(category.group) || search.length >= 3
  const { entries, isLoading, error, more } = useEntries(teamId, category, { search, eventNames, onlySeen: !showUnseen }, typed, isEnabled)
  const usable = isEnabled ? entries.filter(({ id, item }) => accept(item) && !hidden?.has(id)) : []
  const shown = onShowAll ? usable.slice(0, TOP) : usable
  const text = typed.trim()
  // Something that is only planned has no definition yet.
  const isUnknown = custom && text !== '' && text === search && !isLoading && !error && !entries.some(({ item }) => item.name === text)
  const canShowUnseen = !showUnseen && eventNames.length > 0 && (category.group === 'event_properties' || category.group === 'feature_flags')
  const title = titled ? category.title : ''

  if (category.group === 'sql') {
    return text === '' || matches(text, category.title, { group: 'sql', name: 'sql hogql', value: '' }) ? (
      <Group title={title}>
        <Row id="sql write" onSelect={() => onShowAll?.()}>
          Write an SQL expression
        </Row>
      </Group>
    ) : null
  }
  if (shown.length === 0 && !isUnknown) {
    if (onShowAll) return error ? <Failure title={category.title} error={error} /> : null
    if (error) return <Failure title={category.title} error={error} />
    if (isLoading) return <Empty>Loading…</Empty>
    return (
      <>
        <Empty>{more.hasMore ? 'Searching…' : 'Nothing found.'}</Empty>
        {canShowUnseen && <Unseen onSelect={() => setShowUnseen(true)} />}
        <AutoLoad more={more} count={entries.length} />
      </>
    )
  }
  return (
    <>
      {shown.length > 0 && (
        <Group title={title}>
          {shown.map((entry) => (
            <Option key={entry.id} entry={entry} />
          ))}
          {onShowAll && (usable.length > TOP || more.hasMore) && (
            <Row id={`all ${category.id}`} onSelect={onShowAll}>
              Show all {category.title.charAt(0).toLowerCase() + category.title.slice(1)}
            </Row>
          )}
        </Group>
      )}
      {isUnknown && (
        <Group title="Not seen yet">
          <Option entry={custom(text)} note="Use this name" />
        </Group>
      )}
      {!onShowAll && canShowUnseen && !more.hasMore && <Unseen onSelect={() => setShowUnseen(true)} />}
      {!onShowAll && (
        <>
          {more.isLoading && <div className="px-2 py-1.5 text-xs text-muted">Loading more…</div>}
          {more.error && (
            <div className="flex items-center gap-2 px-2 py-1.5 text-xs text-danger">
              {more.error.message}
              <Button size="sm" onClick={more.load}>
                Try again
              </Button>
            </div>
          )}
          <AutoLoad more={more} count={entries.length} />
        </>
      )}
    </>
  )
}

const Unseen = ({ onSelect }: { onSelect: () => void }) => (
  <Row id="unseen" onSelect={onSelect}>
    Show also properties that were never seen with this event
  </Row>
)

const Failure = ({ title, error }: { title: string; error: Error }) => (
  <p role="alert" className="px-2 py-1.5 text-xs text-danger">
    {title}: {error.message}
  </p>
)

function Options({ title, entries }: { title: string; entries: readonly Entry[] }) {
  if (entries.length === 0) return null
  return (
    <Group title={title}>
      {entries.map((entry) => (
        <Option key={entry.id} entry={entry} place={title} />
      ))}
    </Group>
  )
}

function Group({ title, children }: { title: string; children: ReactNode }) {
  const { sync } = useList()
  // After each change of its options.
  useEffect(sync)
  return (
    <div role="group" {...(title !== '' && { 'aria-label': title })} className="pb-1">
      {title !== '' && (
        <div aria-hidden className="px-2 pt-2 pb-1 text-xs font-semibold text-muted uppercase">
          {title}
        </div>
      )}
      {children}
    </div>
  )
}

const LINE = 'group/option flex min-h-7 cursor-pointer items-center gap-2 rounded-sm px-2 py-1 pointer-coarse:min-h-10'

/** Something that the list does by itself. */
function Row({ id, onSelect, children }: { id: string; onSelect: () => void; children: ReactNode }) {
  const { base, active, point } = useList()
  const own = `${base}-${encodeURIComponent(id)}`
  return (
    <div role="option" id={own} aria-selected={false} onMouseMove={() => active !== own && point(own)} onClick={onSelect} className={cx(LINE, 'text-accent', active === own && 'bg-sunken')}>
      {children}
    </div>
  )
}

function Option({ entry, note, place = '' }: { entry: Entry; note?: string; place?: string }) {
  const { base, active, value, point, pick, know, isPinned, togglePin } = useList()
  const id = `${base}-${encodeURIComponent(`${place} ${entry.id}`)}`
  useEffect(() => {
    know(id, entry)
    return () => know(id, null)
  }, [know, id, entry])
  const isPin = isPinned(entry.item)
  return (
    <div
      role="option"
      id={id}
      aria-selected={value === entry.id}
      onMouseMove={() => active !== id && point(id)}
      onClick={() => pick(entry)}
      className={cx(LINE, active === id && 'bg-sunken', value === entry.id && 'font-medium text-accent')}
    >
      <span className="min-w-0 flex-1 truncate">{entry.label}</span>
      {note && <span className="shrink-0 text-xs text-muted">{note}</span>}
      {!note && entry.item.group !== 'sql' && (
        // Only for the mouse. The card of the entry has a button for everyone.
        <span
          aria-hidden
          onClick={(event) => {
            event.stopPropagation()
            togglePin(entry.item)
          }}
          className={cx('shrink-0 rounded-sm p-0.5 text-muted hover:text-text', isPin ? 'group-hover/option:opacity-100' : 'opacity-0 group-hover/option:opacity-100')}
        >
          {isPin ? <PinOff size={12} /> : <Pin size={12} />}
        </span>
      )}
    </div>
  )
}

function SqlEditor({ value, onPick }: { value: string; onPick: (entry: Entry) => void }) {
  const [text, setText] = useState(value)
  const expression = text.trim()
  const save = () => expression !== '' && onPick(toEntry({ group: 'sql', name: expression, value: expression }, expression))
  return (
    <div className="flex flex-col gap-2 p-2">
      <TextArea
        mono
        rows={6}
        aria-label="SQL expression"
        placeholder="properties.$browser = 'Chrome'"
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey)) return
          event.preventDefault()
          save()
        }}
      />
      <p className="text-xs text-muted">
        Such as <code className="font-mono">properties.amount &gt; 10</code> or <code className="font-mono">person.properties.email ilike &apos;%@example.com&apos;</code>.
      </p>
      <div className="flex justify-end">
        <Button size="sm" variant="primary" disabled={expression === ''} onClick={save}>
          {value === '' ? 'Add SQL expression' : 'Update SQL expression'}
        </Button>
      </div>
    </div>
  )
}
