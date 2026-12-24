import { Combobox as Base } from '@base-ui/react/combobox'
import { Check, ChevronsUpDown, RefreshCw, X } from 'lucide-react'
import { type ReactNode, useMemo, useState } from 'react'

import { cx } from '@/lib/cx'

import { IconButton } from './button'
import { CONTROL } from './field'
import { POPUP, POPUP_GROUP_LABEL, POPUP_ITEM } from './popup'

export interface ComboboxOption {
  /** Unique in the whole list. */
  value: string
  label: string
  description?: string
  /** Options with the same group stand together, in the order of the first one. */
  group?: string
}

interface Group {
  value: string
  items: ComboboxOption[]
}

function toGroups(options: readonly ComboboxOption[]): Group[] {
  const groups = new Map<string, Group>()
  for (const option of options) {
    const key = option.group ?? ''
    const group = groups.get(key)
    if (group) group.items.push(option)
    else groups.set(key, { value: key, items: [option] })
  }
  return [...groups.values()]
}

const sameOption = (a: ComboboxOption, b: ComboboxOption) => a.value === b.value

/** The picture before the name of an option, such as a flag. */
type IconOf = (value: string) => ReactNode

function Options({ empty, iconOf }: { empty: ReactNode; iconOf?: IconOf | undefined }) {
  return (
    <>
      <Base.Empty>
        <div className="px-3 py-4 text-muted">{empty}</div>
      </Base.Empty>
      <Base.List className="max-h-[min(20rem,var(--available-height))] scroll-py-1 overflow-y-auto overscroll-contain p-1 data-empty:p-0">
        {(group: Group) => (
          <Base.Group key={group.value} items={group.items}>
            {group.value !== '' && (
              <Base.GroupLabel className={POPUP_GROUP_LABEL}>{group.value}</Base.GroupLabel>
            )}
            <Base.Collection>
              {(option: ComboboxOption) => (
                <Base.Item key={option.value} value={option} className={cx(POPUP_ITEM, 'relative pr-8')}>
                  <span className="flex min-w-0 flex-col">
                    <span className="truncate">
                      {iconOf && <span className="mr-1.5">{iconOf(option.value)}</span>}
                      {option.label}
                    </span>
                    {option.description && (
                      <span className="truncate text-xs text-muted">{option.description}</span>
                    )}
                  </span>
                  <Base.ItemIndicator className="absolute right-2 text-accent">
                    <Check size={14} aria-hidden />
                  </Base.ItemIndicator>
                </Base.Item>
              )}
            </Base.Collection>
          </Base.Group>
        )}
      </Base.List>
    </>
  )
}

interface ComboboxProps {
  options: readonly ComboboxOption[]
  value: string | null
  onChange: (value: string, option: ComboboxOption) => void
  /** Shown for a value that is not in `options`, for example while they load. */
  valueLabel?: string
  placeholder?: string
  searchPlaceholder?: string
  /** Needed where no `Field` gives a label. */
  'aria-label'?: string
  /**
   * Set this when the server searches. The list still shows only what fits the text, so
   * Enter never picks an old option while new ones load.
   */
  onSearch?: (search: string) => void
  loading?: boolean
  empty?: ReactNode
  inline?: boolean
  disabled?: boolean
  defaultOpen?: boolean
  icon?: ReactNode
}

/** Picks one option from a long list, with search inside the popup. */
export function Combobox({
  options,
  value,
  onChange,
  valueLabel,
  placeholder = 'Select…',
  searchPlaceholder = 'Search…',
  'aria-label': ariaLabel,
  onSearch,
  loading = false,
  empty = 'Nothing found.',
  inline = false,
  disabled = false,
  defaultOpen = false,
  icon,
}: ComboboxProps) {
  const groups = useMemo(() => toGroups(options), [options])
  const selected = useMemo<ComboboxOption | null>(() => {
    if (value === null) return null
    return options.find((option) => option.value === value) ?? { value, label: valueLabel ?? value }
  }, [options, value, valueLabel])
  return (
    <Base.Root<ComboboxOption>
      items={groups}
      value={selected}
      onValueChange={(option) => {
        if (option) onChange(option.value, option)
      }}
      isItemEqualToValue={sameOption}
      {...(onSearch && { onInputValueChange: onSearch })}
      disabled={disabled}
      defaultOpen={defaultOpen}
      autoHighlight
    >
      <Base.Trigger
        aria-label={ariaLabel}
        // A letter would choose the first option that begins with it, without a word: also the first
        // one that somebody types before the box to search in is there.
        onKeyDown={(event) => {
          if (event.key.length === 1 && event.key !== ' ') event.preventBaseUIHandler()
        }}
        className={cx(CONTROL, 'flex items-center gap-2 text-left', inline ? 'w-auto max-w-full' : 'w-full')}
      >
        {icon}
        <span className={cx('min-w-0 flex-1 truncate', !selected && 'text-muted')}>
          {selected?.label ?? placeholder}
        </span>
        <ChevronsUpDown size={14} className="shrink-0 text-muted" aria-hidden />
      </Base.Trigger>
      <Base.Portal>
        <Base.Positioner align="start" sideOffset={4} className="z-50">
          <Base.Popup
            aria-label={ariaLabel ?? placeholder}
            className={cx(POPUP, 'w-[max(var(--anchor-width),18rem)] max-w-(--available-width) overflow-hidden')}
          >
            <Base.Input
              aria-label={searchPlaceholder}
              placeholder={searchPlaceholder}
              className="h-9 w-full border-b border-line bg-transparent px-3 outline-none pointer-coarse:text-[1rem]"
            />
            <Options empty={loading ? 'Loading…' : empty} />
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}

interface MultiComboboxProps {
  options: readonly ComboboxOption[]
  values: readonly string[]
  onChange: (values: string[]) => void
  placeholder?: string
  'aria-label'?: string
  onSearch?: (search: string) => void
  loading?: boolean
  /** Lets people add text that is not in the list. */
  allowCustom?: boolean
  /** Shows a line above the list, with a button that asks for the options again. */
  refresh?: { title: string; label: string; isRunning: boolean; run: () => void }
  /** Also for values that are not in the list. */
  iconOf?: IconOf | undefined
  disabled?: boolean
}

/** Picks any number of options, shown as chips. */
export function MultiCombobox({
  options,
  values,
  onChange,
  placeholder,
  'aria-label': ariaLabel,
  onSearch,
  loading = false,
  allowCustom = false,
  refresh,
  iconOf,
  disabled = false,
}: MultiComboboxProps) {
  const [search, setSearch] = useState('')
  const selected = useMemo(
    () => values.map((value) => options.find((option) => option.value === value) ?? { value, label: value }),
    [options, values],
  )
  const text = search.trim()
  /** What was typed counts when somebody goes on, as with Enter. */
  const takeText = () => {
    if (!allowCustom || text === '') return
    if (!values.includes(text)) onChange([...values, text])
    setSearch('')
    onSearch?.('')
  }
  const groups = useMemo(() => {
    const known = options.some((option) => option.value === text) || values.includes(text)
    if (!allowCustom || text === '' || known) return toGroups(options)
    return toGroups([...options, { value: text, label: text, description: 'Use this text' }])
  }, [options, values, text, allowCustom])
  return (
    <Base.Root<ComboboxOption, true>
      multiple
      items={groups}
      value={selected}
      onValueChange={(next, { reason }) => {
        // Escape closes the list. With a closed list it would remove all that was chosen.
        if (reason === 'escape-key') return
        onChange(next.map((option) => option.value))
        setSearch('')
      }}
      inputValue={search}
      onInputValueChange={(next) => {
        setSearch(next)
        onSearch?.(next)
      }}
      isItemEqualToValue={sameOption}
      disabled={disabled}
      autoHighlight
    >
      <Base.Chips
        className={cx(
          CONTROL,
          'flex h-auto min-h-8 w-full flex-wrap items-center gap-1 px-1.5 py-1 focus-within:border-accent focus-within:outline-1 focus-within:outline-accent',
        )}
      >
        <Base.Value>
          {(chips: ComboboxOption[]) =>
            chips.map((chip) => (
              <Base.Chip
                key={chip.value}
                aria-label={chip.label}
                className="flex h-5.5 max-w-full items-center gap-0.5 rounded-sm bg-sunken pl-1.5 outline-none data-highlighted:bg-accent-soft"
              >
                {iconOf && <span className="mr-1 inline-flex shrink-0">{iconOf(chip.value)}</span>}
                <span className="truncate">{chip.label === '' ? '(empty)' : chip.label}</span>
                <Base.ChipRemove
                  aria-label={`Remove ${chip.label}`}
                  className="flex h-full items-center rounded-sm px-1 text-muted hover:text-text"
                >
                  <X size={12} aria-hidden />
                </Base.ChipRemove>
              </Base.Chip>
            ))
          }
        </Base.Value>
        <Base.Input
          aria-label={ariaLabel}
          placeholder={values.length === 0 ? placeholder : undefined}
          onBlur={({ relatedTarget }) => {
            // Going to the list is no end of typing.
            if (!(relatedTarget instanceof Element && relatedTarget.closest('[role=listbox]'))) takeText()
          }}
          className="h-5.5 min-w-16 flex-1 bg-transparent px-1 outline-none pointer-coarse:text-[1rem]"
        />
      </Base.Chips>
      <Base.Portal>
        <Base.Positioner align="start" sideOffset={4} className="z-50">
          <Base.Popup
            aria-label={ariaLabel}
            className={cx(POPUP, 'w-[max(var(--anchor-width),14rem)] max-w-(--available-width) overflow-hidden')}
          >
            {refresh && (
              // The box keeps the focus, or the list would close.
              <div onMouseDown={(event) => event.preventDefault()} className="flex items-center justify-between gap-4 border-b border-line py-0.5 pr-1 pl-3 text-xs text-muted">
                {refresh.title}
                <IconButton
                  size="sm"
                  label={refresh.label}
                  icon={<RefreshCw size={12} aria-hidden />}
                  loading={refresh.isRunning}
                  onClick={refresh.run}
                />
              </div>
            )}
            <Options empty={loading ? 'Loading…' : allowCustom ? 'Type a value.' : 'Nothing found.'} iconOf={iconOf} />
          </Base.Popup>
        </Base.Positioner>
      </Base.Portal>
    </Base.Root>
  )
}
