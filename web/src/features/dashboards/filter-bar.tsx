import { useQuery } from '@tanstack/react-query'
import { SlidersHorizontal, Split } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Field, Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { breakdownsOf, cohortsOf } from '@/components/series/breakdown'
import { BreakdownPicker } from '@/components/series/breakdown-picker'
import { VariableInput } from '@/features/sql/variable-input'

import { type DashboardFilters, type QueryVariable, type Tile, variablesQuery, type VariableValues } from './api'
import { innerQuery } from './names'

const DATES_OF_INSIGHTS = 'Dates of each insight'

export function DatesPicker({ filters, onChange }: { filters: DashboardFilters; onChange: (filters: DashboardFilters) => void }) {
  const { date_from = null, date_to = null } = filters
  const isSet = date_from !== null || date_to !== null
  return (
    <div className="flex items-center gap-1">
      {isSet ? (
        <>
          <DateRangePicker
            value={{ date_from, date_to }}
            // These belong to the range before.
            onChange={(range) => onChange({ ...filters, explicitDate: undefined, ...range })}
          />
          <Button size="sm" variant="ghost" onClick={() => onChange({ ...filters, explicitDate: undefined, date_from: null, date_to: null })}>
            Clear dates
          </Button>
        </>
      ) : (
        <Button onClick={() => onChange({ ...filters, date_from: '-7d', date_to: null })}>{DATES_OF_INSIGHTS}</Button>
      )}
    </div>
  )
}

export function FiltersPicker({ filters, onChange }: { filters: DashboardFilters; onChange: (filters: DashboardFilters) => void }) {
  const teamId = useTeamId()
  const properties = filters.properties ?? []
  return (
    <Popover
      label="Filters"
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

/** One breakdown for all insights that can have one, in place of their own. */
export function DashboardBreakdown({ filters, onChange }: { filters: DashboardFilters; onChange: (filters: DashboardFilters) => void }) {
  const teamId = useTeamId()
  const value = filters.breakdown_filter ?? {}
  const properties = breakdownsOf(value).map(({ property }) => property)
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
  const complete = (properties ?? []).filter(isComplete)
  const others = Object.fromEntries(Object.entries(rest).filter(([, value]) => value !== null && value !== undefined))
  return { ...others, ...(complete.length > 0 && { properties: complete }) }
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
