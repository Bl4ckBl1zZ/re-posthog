import { useIsFetching, useQueryClient } from '@tanstack/react-query'
import { ArrowDownWideNarrow, ArrowUpNarrowWide, ListFilter, Link as LinkIcon, Monitor, RefreshCw, Route, Smartphone, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { type QuerySpec, refreshQuery } from '@/api/query'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { FilterBar } from '@/components/filter-bar'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { toast } from '@/components/toast'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { useShortcut } from '@/lib/shortcuts'

import { DomainPicker } from './domains'
import { Presets, useActivePreset } from './presets'
import { type Comparison, type Device, PERCENTILES, rangeOf } from './search'
import { MEASURES, sortOf } from './sorting'
import { useWebState } from './use-search'

const COMPARE: { value: Comparison; label: string }[] = [
  { value: 'none', label: 'No comparison between periods' },
  { value: 'previous', label: 'Compare to previous period' },
  { value: 'year', label: 'Compare to a year before' },
]

type Part = 'compare' | 'filters' | 'goal' | 'presets' | 'percentile' | 'sort' | 'reload'

interface WebFilterBarProps {
  /** What a page has besides dates, clean paths and the domain. `goal` is in the filters. */
  parts?: readonly Part[]
  /** In the row of the dates. */
  children?: ReactNode
}

/** Dates, comparison, goal and conditions for everything below. Stays in sight while the page scrolls. */
export function WebFilterBar({ parts = ['reload', 'compare', 'filters', 'goal', 'presets', 'sort'], children }: WebFilterBarProps) {
  const has = (part: Part) => parts.includes(part)
  const { search, change } = useWebState()
  /** On a phone, the row of buttons is behind one. */
  const [isOpen, setOpen] = useState(false)
  return (
    <div className="z-10 -mx-1 mb-4 flex flex-wrap items-center justify-between gap-2 bg-page px-1 py-2 md:sticky md:top-12">
      <div className="flex min-w-0 grow flex-wrap items-center gap-2">
        {has('reload') && <ReloadAll />}
        <DateRangePicker
          value={rangeOf(search)}
          onChange={({ date_from, date_to }) => change({ from: date_from ?? undefined, to: date_to ?? undefined })}
        />
        {has('compare') && (
          <Select
            aria-label="Comparison"
            inline
            options={COMPARE}
            // There is nothing before all time.
            disabled={rangeOf(search).date_from === 'all'}
            value={rangeOf(search).date_from === 'all' ? 'none' : (search.compare ?? 'previous')}
            onChange={(compare) => change({ compare })}
          />
        )}
        {children}
        <span className="ml-auto sm:hidden">
          <IconButton variant="secondary" label={isOpen ? 'Hide filters' : 'Show filters'} aria-expanded={isOpen} icon={<ListFilter size={14} aria-hidden />} onClick={() => setOpen(!isOpen)} />
        </span>
      </div>
      <div className={cx('flex flex-wrap items-center gap-2', !isOpen && 'max-sm:hidden')}>
        <ShareButton />
        {has('percentile') && <PercentilePicker />}
        {has('presets') && <Presets />}
        {has('filters') && <FiltersButton withGoal={has('goal')} />}
        <CleanPaths />
        <DomainPicker />
        {has('sort') && <SortNote />}
      </div>
    </div>
  )
}

/** Calculates all tiles of the page again, past what the server keeps. */
export function ReloadAll() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const isRunning = useIsFetching({ queryKey: ['query', teamId] }) > 0
  const reload = () => {
    const queries = client.getQueryCache().findAll({ queryKey: ['query', teamId], type: 'active' })
    for (const { queryKey } of queries) {
      const spec = queryKey[2] as QuerySpec | null
      if (spec) void refreshQuery(client, teamId, spec)
    }
    // Lists that are no queries of this kind.
    for (const key of ['web-recordings', 'web-errors', 'web-sessions']) void client.invalidateQueries({ queryKey: [key, teamId] })
  }
  useShortcut('mod+alt+r', 'Reload all tiles', reload, { group: 'Web analytics' })
  return <IconButton label="Reload" loading={isRunning} icon={<RefreshCw size={14} aria-hidden />} onClick={reload} variant="secondary" />
}

function ShareButton() {
  const { preset, isChanged } = useActivePreset()
  const share = () => {
    const url = new URL(window.location.href)
    // Shorter, and it follows later changes of the saved filters.
    if (preset && !isChanged) url.search = `?preset=${encodeURIComponent(preset.short_id)}`
    void copyText(url.href).then(
      () => toast.success('Link copied'),
      (error: unknown) => toast.error('Could not copy the link', error instanceof Error ? error.message : undefined),
    )
  }
  return <IconButton label="Copy link to this view" variant="secondary" icon={<LinkIcon size={14} aria-hidden />} onClick={share} />
}

export function Segmented<T extends string>({
  label,
  options,
  value,
  onChange,
}: {
  label: string
  options: readonly { value: T; label: ReactNode; title?: string }[]
  value: T | undefined
  onChange: (value: T) => void
}) {
  return (
    <div role="group" aria-label={label} className="inline-flex">
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          title={option.title}
          aria-pressed={option.value === value}
          onClick={() => onChange(option.value)}
          className={cx(
            'inline-flex h-8 items-center gap-1.5 border border-l-0 border-control px-3 font-medium outline-offset-[-2px] first:rounded-l-md first:border-l last:rounded-r-md',
            option.value === value ? 'bg-solid text-on-solid' : 'bg-surface hover:bg-sunken',
          )}
        >
          {option.label}
        </button>
      ))}
    </div>
  )
}

function PercentilePicker() {
  const { search, change } = useWebState()
  return (
    <Segmented
      label="Percentile"
      options={PERCENTILES.map((value) => ({
        value,
        label: value.toUpperCase(),
        ...(value === 'p75' && { title: 'Three of four are faster. Google judges sites by this one.' }),
        ...(value === 'p90' && { title: 'Nine of ten are faster. A good baseline.' }),
      }))}
      value={search.percentile ?? 'p90'}
      onChange={(percentile) => change({ percentile })}
    />
  )
}

const DEVICE_OPTIONS = [
  { value: 'Desktop', label: 'Desktop', Icon: Monitor, title: 'Laptops and desktops' },
  { value: 'Mobile', label: 'Mobile', Icon: Smartphone, title: 'Phones and tablets' },
] as const

/** A second press on the same kind shows all devices again. */
export function DeviceToggle() {
  const { search, change } = useWebState()
  const toggle = (device: Device) => change({ device: device === search.device ? undefined : device })
  return (
    <Segmented
      label="Device"
      options={DEVICE_OPTIONS.map(({ value, label, Icon, title }) => ({
        value,
        title,
        label: (
          <>
            <Icon size={14} aria-hidden /> {label}
          </>
        ),
      }))}
      value={search.device}
      onChange={toggle}
    />
  )
}

export function FiltersButton({ withGoal }: { withGoal: boolean }) {
  const { search, change } = useWebState()
  const [open, setOpen] = useState(false)
  const { filters = [], goal, device } = search
  const count = filters.length + (withGoal && goal ? 1 : 0) + (device ? 1 : 0)
  const toggle = (next: Device) => change({ device: next === device ? undefined : next })
  useShortcut('mod+alt+f', 'Filters', () => setOpen(!open), { group: 'Web analytics' })
  useShortcut('mod+alt+p', 'Only desktops', () => toggle('Desktop'), { group: 'Web analytics' })
  useShortcut('mod+alt+m', 'Only phones and tablets', () => toggle('Mobile'), { group: 'Web analytics' })
  const heading = 'text-xs font-semibold text-muted uppercase'
  return (
    <Popover
      label="Filters"
      align="end"
      open={open}
      onOpenChange={setOpen}
      trigger={
        <Button icon={<ListFilter size={14} aria-hidden />} aria-label={count > 0 ? `Filters: ${count}` : 'Filters'}>
          Filters
          {count > 0 && <span className="rounded-full bg-accent-soft px-1.5 text-xs text-accent tabular-nums">{count}</span>}
        </Button>
      }
    >
      <div className="flex w-96 max-w-full flex-col gap-4 p-3">
        <section aria-label="Property filters" className="flex flex-col gap-2">
          <h3 className={heading}>Property filters</h3>
          <FilterBar
            groups={['event_properties', 'session_properties', 'person_properties', 'cohorts']}
            filters={filters}
            eventNames={['$pageview']}
            onChange={(next) => change({ filters: next.length > 0 ? next : undefined })}
          />
        </section>
        <section aria-label="Device filters" className="flex flex-col items-start gap-2 border-t border-line pt-4">
          <h3 className={heading}>Device filters</h3>
          <DeviceToggle />
        </section>
        {withGoal && (
          <section aria-label="Conversion goal" className="flex flex-col gap-2 border-t border-line pt-4">
            <h3 className={heading}>Conversion goal</h3>
            <GoalPicker />
          </section>
        )}
      </div>
    </Popover>
  )
}

function GoalPicker() {
  const teamId = useTeamId()
  const { search, change } = useWebState()
  const { goal } = search
  return (
    <span className="flex items-center gap-1">
      <span className="min-w-0 flex-1">
        <EventPicker
          teamId={teamId}
          aria-label="Conversion goal"
          onlyNamed
          value={
            !goal
              ? null
              : 'actionId' in goal
                ? { type: 'action', id: goal.actionId, name: goal.name }
                : { type: 'event', event: goal.customEventName }
          }
          onChange={(entity) => {
            // The chart has other numbers with a goal.
            if (entity.type === 'action') change({ goal: { actionId: entity.id, name: entity.name }, chart: undefined })
            else if (entity.event !== null) change({ goal: { customEventName: entity.event }, chart: undefined })
          }}
        />
      </span>
      {goal && (
        <IconButton
          label="Remove the conversion goal"
          icon={<X size={14} aria-hidden />}
          variant="ghost"
          onClick={() => change({ goal: undefined, chart: undefined })}
        />
      )}
    </span>
  )
}

/** A button that is on or off, and says so by a small switch in it. */
export function ToggleButton({ label, icon, isOn, title, onChange }: { label: string; icon: ReactNode; isOn: boolean; title: string; onChange: (isOn: boolean) => void }) {
  return (
    <Button role="switch" aria-checked={isOn} title={title} icon={icon} onClick={() => onChange(!isOn)}>
      {label}
      <span aria-hidden className={cx('ml-1 flex h-4 w-7 items-center rounded-full p-0.5 transition-colors', isOn ? 'bg-accent' : 'bg-control')}>
        <span className={cx('size-3 rounded-full bg-surface transition-transform', isOn && 'translate-x-3')} />
      </span>
    </Button>
  )
}

export function CleanPaths() {
  const { search, change } = useWebState()
  return (
    <ToggleButton
      label="Path cleaning"
      icon={<Route size={14} aria-hidden />}
      title="Shows pages that differ only in an id as one, by the rules in the settings of the project"
      isOn={search.clean ?? true}
      onChange={(clean) => change({ clean })}
    />
  )
}

/** Says how all tables are sorted, and takes it back. */
function SortNote() {
  const { search, change } = useWebState()
  const sort = sortOf(search)
  if (!sort) return null
  const Icon = sort.descending ? ArrowDownWideNarrow : ArrowUpNarrowWide
  const { label } = MEASURES[sort.column]!
  return (
    <Button icon={<Icon size={14} aria-hidden />} aria-label={`Sorted by ${label}. Take it back`} onClick={() => change({ sort: undefined })}>
      Sort by: {label}
      <X size={14} aria-hidden />
    </Button>
  )
}
