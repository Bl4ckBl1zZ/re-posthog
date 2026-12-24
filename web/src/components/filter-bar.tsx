import { Popover as Base } from '@base-ui/react/popover'
import { Braces, CodeXml, Flag, type LucideIcon, MousePointerClick, Play, Plus, ScrollText, Timer, User, Users, X } from 'lucide-react'
import { type ReactNode, useRef, useState } from 'react'

import { useTeamId } from '@/app/session'

import { Button } from './button'
import { POPUP } from './popup'
import { describeFilter, type FilterType, isComplete, type PropertyFilter } from './property-filter/filter'
import { filterIcon } from './property-filter/filter-icon'
import { canEdit, FilterRow } from './property-filter/filter-row'
import { Select } from './select'
import { type Accept, filterOf, type TaxonomicGroup, TaxonomicPicker } from './taxonomic-picker'

interface FilterBarProps {
  /** What can be filtered by, in the order of the picker. */
  groups: TaxonomicGroup[]
  filters: PropertyFilter[]
  /** Only ever gets conditions that are finished. */
  onChange: (filters: PropertyFilter[]) => void
  match?: 'AND' | 'OR'
  /** With it, people can choose whether all or any must be true. */
  onMatch?: (match: 'AND' | 'OR') => void
  eventNames?: string[]
  /** Leaves out what cannot be used here, such as properties of another kind of group. Also when a chip gets another property. */
  accept?: Accept
  /** More controls in the same row, before the filters. */
  children?: ReactNode
  /** That of the page if missing. */
  teamId?: number
}

/** Conditions as chips in one row. "Filter" adds one of any kind. A click on a chip changes it. */
export function FilterBar({ teamId, ...props }: FilterBarProps) {
  return teamId === undefined ? <BarOfPage {...props} /> : <Bar {...props} teamId={teamId} />
}

function BarOfPage(props: Omit<FilterBarProps, 'teamId'>) {
  return <Bar {...props} teamId={useTeamId()} />
}

function Bar({ teamId, groups, filters, onChange, match = 'AND', onMatch, eventNames, accept, children }: FilterBarProps & { teamId: number }) {
  /** Picked, but still without a value. Nobody else knows about it until it is finished. */
  const [draft, setDraft] = useState<PropertyFilter | null>(null)
  // What stands in the groups of the picker can also take the place of the property in a chip.
  const types: FilterType[] = [
    ...new Set(groups.flatMap((group) => filterOf({ group, name: '', value: '' })?.type ?? []).filter((type): type is FilterType => type !== 'person_metadata')),
  ]
  const chip = { teamId, types, eventNames, accept }
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      {children}
      {onMatch && filters.length > 1 && (
        <Select
          inline
          aria-label="Match"
          options={[
            { value: 'AND', label: 'All filters' },
            { value: 'OR', label: 'Any filter' },
          ]}
          value={match}
          onChange={onMatch}
        />
      )}
      {filters.length > 0 && (
        <ul aria-label="Filters" className="contents">
          {filters.map((filter, index) => (
            <li key={index} className="max-w-full min-w-0">
              <FilterChip {...chip} filter={filter} onChange={(next) => onChange(filters.with(index, next))} onRemove={() => onChange(filters.toSpliced(index, 1))} />
            </li>
          ))}
        </ul>
      )}
      {draft && (
        <FilterChip
          {...chip}
          filter={draft}
          defaultOpen
          onChange={() => undefined}
          onClose={(last) => {
            setDraft(null)
            // Without a value it says nothing, so it goes away again.
            if (last && isComplete(last)) onChange([...filters, last])
          }}
          onRemove={() => setDraft(null)}
        />
      )}
      <TaxonomicPicker
        teamId={teamId}
        groups={groups}
        {...(eventNames && { eventNames })}
        {...(accept && { accept })}
        trigger={
          <Button icon={<Plus size={14} aria-hidden />}>
            Filter
          </Button>
        }
        onPick={(item) => {
          const next = filterOf(item)
          if (!next) return
          if (isComplete(next)) onChange([...filters, next])
          else setDraft(next)
        }}
      />
    </div>
  )
}

const ICONS: Record<PropertyFilter['type'], LucideIcon> = {
  event: Braces,
  event_metadata: Braces,
  person: User,
  person_metadata: User,
  session: Timer,
  group: Users,
  cohort: Users,
  flag: Flag,
  feature: Flag,
  element: MousePointerClick,
  recording: Play,
  log_entry: ScrollText,
  hogql: CodeXml,
}

interface FilterChipProps {
  teamId: number
  types: readonly FilterType[]
  filter: PropertyFilter
  /** Gets every change that is finished, at once. */
  onChange: (filter: PropertyFilter) => void
  onRemove: () => void
  /** Gets the last state when the popup closes. `null` if it was removed. */
  onClose?: (filter: PropertyFilter | null) => void
  eventNames?: string[] | undefined
  accept?: Accept | undefined
  defaultOpen?: boolean
}

/** One condition in a round box. A click opens it for changes, the cross takes it away. */
export function FilterChip({ teamId, types, filter, onChange, onRemove, onClose, eventNames, accept, defaultOpen = false }: FilterChipProps) {
  const [open, setOpen] = useState(defaultOpen)
  /** What is in the boxes, which can be unfinished while the chip still shows the last state that counts. */
  const [edited, setEdited] = useState<PropertyFilter | null>(null)
  const shown = edited ?? filter
  const counted = isComplete(shown) ? shown : filter
  const text = describeFilter(counted)
  const Icon = ICONS[filter.type] ?? Braces
  const canChange = canEdit(filter, ['hogql'])
  const popup = useRef<HTMLDivElement>(null)
  const change = (next: PropertyFilter) => {
    setEdited(next)
    if (isComplete(next)) onChange(next)
  }
  const close = () => {
    setOpen(false)
    setEdited(null)
    onClose?.(shown)
  }
  const label = (
    <>
      {filterIcon(counted) ?? <Icon size={14} className="shrink-0 text-muted" aria-hidden />}
      <span className="max-w-72 truncate" title={text}>
        {text}
      </span>
    </>
  )
  return (
    <span className="inline-flex h-8 max-w-full items-center rounded-full border border-line bg-sunken pr-1 pl-2.5 hover:border-control">
      {canChange ? (
        <Base.Root open={open} onOpenChange={(next) => (next ? setOpen(true) : close())}>
          <Base.Trigger render={<button type="button" className="flex h-full min-w-0 items-center gap-1.5 rounded-full" />}>{label}</Base.Trigger>
          <Base.Portal>
            <Base.Positioner align="start" sideOffset={4} collisionPadding={8} className="z-50">
              <Base.Popup
                ref={popup}
                aria-label="Change filter"
                // The property was picked just now. What is missing is the value.
                initialFocus={() => popup.current?.querySelector<HTMLElement>('[aria-label=Values], [aria-label=Value]') ?? true}
                className={`${POPUP} w-[min(36rem,var(--available-width))] p-2`}>
                <form
                  className="flex items-start gap-2"
                  onSubmit={(event) => {
                    event.preventDefault()
                    event.stopPropagation()
                    close()
                  }}
                >
                  <FilterRow teamId={teamId} types={types} filter={shown} onChange={change} eventNames={eventNames} accept={accept} />
                  <Button type="submit" variant="primary">
                    Done
                  </Button>
                </form>
              </Base.Popup>
            </Base.Positioner>
          </Base.Portal>
        </Base.Root>
      ) : (
        <span className="flex min-w-0 items-center gap-1.5">{label}</span>
      )}
      <button
        type="button"
        aria-label={`Remove filter: ${text}`}
        onClick={() => {
          onClose?.(null)
          onRemove()
        }}
        className="ml-0.5 flex size-6 shrink-0 items-center justify-center rounded-full text-muted hover:bg-surface hover:text-text"
      >
        <X size={12} aria-hidden />
      </button>
    </span>
  )
}
