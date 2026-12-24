import { useQuery } from '@tanstack/react-query'
import { Ellipsis, Palette, Settings, SlidersHorizontal, Split } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { Button, LinkButton } from '@/components/button'
import { Field, Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { describeFilter, isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { type BreakdownFilter, breakdownsOf, cohortsOf } from '@/components/series/breakdown'
import { BreakdownPicker } from '@/components/series/breakdown-picker'
import { Select } from '@/components/select'
import { VariableInput } from '@/features/sql/variable-input'
import { propertyLabel } from '@/lib/labels'

import { type DashboardFilters, type QueryVariable, type Tile, variablesQuery, type VariableValues } from './api'
import { DatesPicker, describeDates } from './dates-picker'
import { conditionsOf } from './insight-info'
import { innerQuery } from './names'

type Filters = { filters: DashboardFilters; onChange: (filters: DashboardFilters) => void }

export function DashboardDates({ filters, onChange, ...open }: Filters & { open?: boolean; onOpenChange?: (open: boolean) => void }) {
  return <DatesPicker value={filters} placeholder="Dates of each insight" onChange={(dates) => onChange({ ...filters, ...dates })} {...open} />
}

export const INTERVALS = ['hour', 'day', 'week', 'month'] as const
/** An own one stays in the list, such as minutes. */
const withOwn = (options: { value: string; label: string }[], value: string) => (options.some((option) => option.value === value) ? options : [...options, { value, label: value }])

/** Hours, days, weeks or months for all insights over time. */
export function IntervalPicker({ filters, onChange }: Filters) {
  const value = filters.interval ?? INHERIT
  return (
    <span className="inline-flex items-center gap-2">
      <span className="text-muted">grouped by</span>
      <Select
        inline
        aria-label="Grouped by"
        value={value}
        options={withOwn([{ value: INHERIT, label: 'each insight’s interval' }, ...INTERVALS.map((interval) => ({ value: interval, label: interval }))], value)}
        onChange={(next) => onChange({ ...filters, interval: next === INHERIT ? null : next })}
      />
    </span>
  )
}

const INHERIT = 'inherit'

/** Test users: as each insight has it, always without them, or always with them. */
export function TestUsersPicker({ value, onChange, inherit }: { value: boolean | null | undefined; onChange: (value: boolean | null) => void; inherit: string }) {
  const teamId = useTeamId()
  const now = value === true ? 'without' : value === false ? 'with' : INHERIT
  return (
    <div className="flex items-end gap-1">
      <div className="min-w-0 flex-1">
        <Field label="Internal and test users">
          <Select
            value={now}
            options={[
              { value: INHERIT, label: inherit },
              { value: 'without', label: 'Filter out' },
              { value: 'with', label: 'Include' },
            ]}
            onChange={(next) => onChange(next === INHERIT ? null : next === 'without')}
          />
        </Field>
      </div>
      <LinkButton
        variant="ghost"
        aria-label="Settings of internal and test users"
        title="Settings of internal and test users"
        icon={<Settings size={14} aria-hidden />}
        to="/project/$teamId/settings/project"
        hash="internal-user-filtering"
        params={{ teamId }}
      />
    </div>
  )
}

const NO_COMPARISON = 'none'
const PREVIOUS = 'previous'
const EARLIER = ['-1d', '-1w', '-1m', '-1y'] as const
const EARLIER_LABELS: Record<string, string> = { '-1d': '1 day earlier', '-1w': '1 week earlier', '-1m': '1 month earlier', '-1y': '1 year earlier' }

function ComparisonPicker({ filters, onChange }: Filters) {
  const { compareFilter } = filters
  const value = !compareFilter ? INHERIT : compareFilter.compare !== true ? NO_COMPARISON : (compareFilter.compare_to ?? PREVIOUS)
  return (
    <Field label="Comparison">
      <Select
        value={value}
        options={withOwn(
          [
            { value: INHERIT, label: 'Each insight’s comparison' },
            { value: NO_COMPARISON, label: 'No comparison' },
            { value: PREVIOUS, label: 'Previous period' },
            ...EARLIER.map((earlier) => ({ value: earlier, label: EARLIER_LABELS[earlier]! })),
          ],
          value,
        )}
        onChange={(next) =>
          onChange({
            ...filters,
            compareFilter:
              next === INHERIT ? null : next === NO_COMPARISON ? { compare: false } : next === PREVIOUS ? { compare: true } : { compare: true, compare_to: next },
          })
        }
      />
    </Field>
  )
}

/** What is used less often, behind three dots. */
export function AdvancedFilters({ filters, onChange, onColors }: Filters & { onColors?: (() => void) | undefined }) {
  const count = Number(typeof filters.filterTestAccounts === 'boolean') + Number(Boolean(filters.compareFilter))
  return (
    <Popover
      label="More filters"
      trigger={
        <Button icon={<Ellipsis size={16} aria-hidden />} aria-label={count > 0 ? `More filters, ${count} set` : 'More filters'}>
          {count > 0 && <span className="rounded-sm bg-accent-soft px-1 text-xs text-accent tabular-nums">{count}</span>}
        </Button>
      }
    >
      <div className="flex w-[min(22rem,calc(100vw-2rem))] flex-col gap-3 p-3">
        <p className="text-muted">Replaces what the insights of this dashboard have.</p>
        <TestUsersPicker inherit="As each insight has it" value={filters.filterTestAccounts} onChange={(filterTestAccounts) => onChange({ ...filters, filterTestAccounts })} />
        <ComparisonPicker filters={filters} onChange={onChange} />
        {onColors && (
          <div>
            <Button size="sm" icon={<Palette size={14} aria-hidden />} onClick={onColors}>
              Colours of breakdowns
            </Button>
          </div>
        )}
      </div>
    </Popover>
  )
}

export function FiltersPicker({ filters, onChange, ...open }: Filters & { open?: boolean; onOpenChange?: (open: boolean) => void }) {
  const teamId = useTeamId()
  const properties = filters.properties ?? []
  return (
    <Popover
      label="Filters"
      {...open}
      trigger={
        <Button icon={<SlidersHorizontal size={14} className="text-muted" aria-hidden />}>
          {properties.length === 0 ? 'Filters' : `Filters (${properties.length})`}
        </Button>
      }
    >
      <div className="w-[min(44rem,calc(100vw-2rem))] p-3">
        <PropertyFilterEditor teamId={teamId} filters={properties} onChange={(next) => onChange({ ...filters, properties: next })} />
      </div>
    </Popover>
  )
}

/** As people read them: "Browser" and not "$browser". */
const namesOf = (filter: BreakdownFilter) => breakdownsOf(filter).map(({ property, type }) => (type === 'hogql' ? String(property) : propertyLabel(String(property), type)))

/** One breakdown for all insights that can have one, in place of their own. */
export function DashboardBreakdown({ filters, onChange }: Filters) {
  const teamId = useTeamId()
  const value = filters.breakdown_filter ?? {}
  const properties = namesOf(value)
  const isByCohort = cohortsOf(value).length > 0
  const by = isByCohort ? 'cohorts' : properties.join(', ')
  return (
    <Popover
      label="Breakdown"
      trigger={
        <Button icon={<Split size={14} className="text-muted" aria-hidden />}>
          <span className="max-w-60 truncate">{by === '' ? 'Breakdown' : `Breakdown by ${by}`}</span>
        </Button>
      }
    >
      <div className="flex w-[min(26rem,calc(100vw-2rem))] flex-col gap-2 p-3">
        <BreakdownPicker
          teamId={teamId}
          value={value}
          max={1}
          onChange={(next) => {
            const isSet = breakdownsOf(next).length > 0 || cohortsOf(next).length > 0
            onChange({ ...filters, breakdown_filter: isSet ? next : null })
          }}
        />
        <p className="text-xs text-muted">
          For trends, funnels and retention, in place of the breakdown they have. SQL can use it with {'{filters.breakdown(…)}'}. Others stay as they are.
        </p>
      </div>
    </Popover>
  )
}

/** What can be sent: without rows that are not finished. */
export function completeFilters(filters: DashboardFilters): DashboardFilters {
  const { properties, ...rest } = filters
  // Those that came from PostHog can be groups, which are finished.
  if (properties && !Array.isArray(properties)) return { ...completeFilters(rest), properties }
  const complete = (properties ?? []).filter(isComplete)
  const others = Object.fromEntries(Object.entries(rest).filter(([, value]) => value !== null && value !== undefined))
  return { ...others, ...(complete.length > 0 && { properties: complete }) }
}

const NAMES: Record<string, string> = { interval: 'Interval', properties: 'Filters', breakdown_filter: 'Breakdown', filterTestAccounts: 'Internal and test users', compareFilter: 'Comparison' }

function describe(key: string, filters: DashboardFilters): string {
  switch (key) {
    case 'dates':
      return filters.date_from || filters.date_to ? describeDates(filters) : 'of each insight'
    case 'interval':
      return filters.interval ?? 'of each insight'
    case 'properties':
      return conditionsOf(filters.properties).map((condition) => describeFilter(condition)).join(', ') || 'none'
    case 'breakdown_filter': {
      const by = namesOf(filters.breakdown_filter ?? {})
      return by.length > 0 ? by.join(', ') : cohortsOf(filters.breakdown_filter ?? {}).length > 0 ? 'cohorts' : 'of each insight'
    }
    case 'filterTestAccounts':
      return filters.filterTestAccounts === true ? 'filtered out' : filters.filterTestAccounts === false ? 'included' : 'as each insight has it'
    case 'compareFilter':
      return !filters.compareFilter ? 'of each insight' : filters.compareFilter.compare ? (EARLIER_LABELS[filters.compareFilter.compare_to ?? ''] ?? 'previous period') : 'none'
    default:
      return 'changed'
  }
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

/** What differs from the dashboard as it is saved, one line for each filter. */
export function unsavedFilters(now: { filters: DashboardFilters; variables: VariableValues }, saved: { filters: DashboardFilters; variables: VariableValues }): string[] {
  const [a, b] = [completeFilters(now.filters), completeFilters(saved.filters)]
  const isDate = (key: string) => ['date_from', 'date_to', 'explicitDate'].includes(key)
  const keys = [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((key) => !same(a[key], b[key]))
  const lines = [...new Set(keys.map((key) => (isDate(key) ? 'dates' : key)))].map((key) => `${key === 'dates' ? 'Dates' : (NAMES[key] ?? key)}: ${describe(key, a)}`)
  const ids = [...new Set([...Object.keys(now.variables), ...Object.keys(saved.variables)])].filter((id) => !same(now.variables[id], saved.variables[id]))
  return [...lines, ...ids.map((id) => `${(now.variables[id] ?? saved.variables[id])?.code_name ?? 'Variable'}: ${now.variables[id] ? show(now.variables[id].value) : 'as it was'}`)]
}

/** The variables of all SQL insights on the dashboard, by id. */
function usedVariables(tiles: readonly Tile[]): Map<string, { code_name: string; value: unknown }> {
  const used = new Map<string, { code_name: string; value: unknown }>()
  for (const { insight } of tiles) {
    const variables = insight && (innerQuery(insight.query).variables as VariableValues | null | undefined)
    for (const [id, { code_name, value }] of Object.entries(variables ?? {})) if (!used.has(id)) used.set(id, { code_name, value })
  }
  return used
}

interface VariablesBarProps {
  tiles: readonly Tile[]
  values: VariableValues
  onChange: (values: VariableValues) => void
}

export function VariablesBar({ tiles, values, onChange }: VariablesBarProps) {
  const used = usedVariables(tiles)
  const known = useQuery({ ...variablesQuery(useTeamId()), enabled: used.size > 0 })
  if (used.size === 0) return null
  return (
    <div className="flex flex-wrap gap-3">
      {[...used].map(([id, own]) => {
        const variable = known.data?.results.find((item) => item.id === id)
        const value = values[id] ? values[id].value : (own.value ?? variable?.default_value ?? '')
        const label = variable?.name ?? own.code_name
        const set = (next: unknown) => onChange({ ...values, [id]: { variableId: id, code_name: own.code_name, value: next } })
        return variable?.type === 'List' || variable?.type === 'Boolean' ? (
          <div key={id} className={variable.is_multi ? 'w-64' : 'w-44'}>
            <VariableInput label={label} variable={variable} value={value} onChange={set} />
          </div>
        ) : (
          // Text boxes keep what is typed until it is sent.
          <TypedInput key={`${id} ${JSON.stringify(value)}`} label={label} type={variable?.type ?? 'String'} value={value} onChange={set} />
        )
      })}
    </div>
  )
}

const show = (value: unknown) => (typeof value === 'string' ? value : value === null || value === undefined ? '' : JSON.stringify(value))

interface TypedInputProps {
  label: string
  type: QueryVariable['type']
  value: unknown
  onChange: (value: unknown) => void
}

/** Sends the text when it is done, since each change runs the queries of all tiles. */
function TypedInput({ label, type, value, onChange }: TypedInputProps) {
  const text = show(value)
  const send = (next: string) => {
    if (next === text) return
    if (type !== 'Number') return onChange(next)
    if (next.trim() !== '' && Number.isFinite(Number(next))) onChange(Number(next))
  }
  return (
    <Field label={label}>
      <Input
        // A field for dates would show `-7d` or a time as empty.
        type={type === 'Date' && /^(\d{4}-\d\d-\d\d)?$/.test(text) ? 'date' : 'text'}
        {...(type === 'Number' && { inputMode: 'decimal' as const })}
        defaultValue={text}
        onBlur={(event) => send(event.currentTarget.value)}
        onKeyDown={(event) => event.key === 'Enter' && send(event.currentTarget.value)}
      />
    </Field>
  )
}
