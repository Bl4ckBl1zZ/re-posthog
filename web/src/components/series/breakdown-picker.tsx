import { Plus, Split, X } from 'lucide-react'
import { useState } from 'react'

import { propertyLabel } from '@/lib/labels'

import { Button, IconButton } from '../button'
import { Input } from '../field'
import { useCohortChoices } from '../property-filter/api'
import type { FilterType, PropertyFilter } from '../property-filter/filter'
import { KeyPicker } from '../property-filter/key-picker'
import type { TaxonomicItem } from '../taxonomic/groups'
import {
  type Breakdown,
  type BreakdownFilter,
  breakdownsOf,
  cohortsOf,
  DEFAULT_LIMIT,
  withBreakdowns,
  withCohorts,
} from './breakdown'

interface BreakdownPickerProps {
  teamId: number
  value: BreakdownFilter
  onChange: (value: BreakdownFilter) => void
  /** Trends can have three, funnels one. */
  max?: 1 | 2 | 3
  /** Properties that these events never had are left out, until someone asks for them. */
  eventNames?: readonly string[]
}

const PICKABLE = ['event', 'person', 'feature', 'event_metadata', 'group', 'element', 'session', 'hogql'] as const
/** The server knows no selector of a click as a value. */
const isPossible = ({ group, value }: TaxonomicItem) => group !== 'elements' || value !== 'selector'
type Pickable = Exclude<(typeof PICKABLE)[number], 'feature'>
const isPickable = (item: Breakdown): item is Breakdown & { type: Exclude<Pickable, 'hogql'> } =>
  item.type !== 'hogql' && (PICKABLE as readonly string[]).includes(item.type)

function toFilter(item: Breakdown & { type: Exclude<Pickable, 'hogql'> }) {
  const base = { key: item.property, operator: 'exact' } as const
  // The value of a flag is a property of the event. Only the picker keeps the two apart.
  if (item.type === 'event' && item.property.startsWith('$feature/')) return { ...base, type: 'feature' as const }
  return item.type === 'group'
    ? { ...base, type: 'group' as const, group_type_index: item.group_type_index ?? 0 }
    : { ...base, type: item.type }
}

/** Splits a result by up to three properties, or by cohorts. */
export function BreakdownPicker({ teamId, value, onChange, max = 3, eventNames }: BreakdownPickerProps) {
  const [adding, setAdding] = useState(false)
  const items = breakdownsOf(value)
  const cohorts = cohortsOf(value)
  const cohortNames = useCohortChoices(teamId, '', cohorts.length > 0)
  const setItems = (next: Breakdown[]) => onChange(withBreakdowns(value, next, max === 1))
  // Cohorts and properties cannot be mixed. More cohorts always can be added.
  const types: FilterType[] =
    cohorts.length > 0 ? ['cohort'] : items.length > 0 ? [...PICKABLE] : [...PICKABLE, 'cohort']
  const hasRoom = cohorts.length > 0 || items.length < max

  const add = (filter: PropertyFilter) => {
    setAdding(false)
    if (filter.type === 'cohort') {
      if (filter.value !== null && !cohorts.includes(filter.value)) onChange(withCohorts(value, [...cohorts, filter.value]))
      return
    }
    const item = fromFilter(filter)
    if (item && !items.some((other) => isSame(other, item))) setItems([...items, item])
  }
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      {items.length > 0 && (
        <ul className="flex w-full flex-col gap-2">
          {items.map((item, index) => (
            <li key={index} aria-label={`By ${labelOf(item)}`} className="flex w-full max-w-96 items-center gap-1.5">
              <div className="min-w-0 flex-1">
                {isPickable(item) ? (
                  <KeyPicker
                    teamId={teamId}
                    types={PICKABLE}
                    label="Break down by"
                    placeholder="Property"
                    filter={toFilter(item)}
                    accept={isPossible}
                    {...(eventNames && { eventNames })}
                    onPick={(filter) => {
                      const next = fromFilter(filter)
                      if (next) setItems(items.with(index, next))
                    }}
                  />
                ) : (
                  <span className="flex min-h-8 items-center rounded-md bg-sunken px-2.5 font-mono text-xs wrap-anywhere">
                    {item.property}
                  </span>
                )}
              </div>
              <IconButton
                label={`Remove breakdown by ${labelOf(item)}`}
                icon={<X size={14} aria-hidden />}
                onClick={() => setItems(items.toSpliced(index, 1))}
              />
            </li>
          ))}
        </ul>
      )}
      {cohorts.length > 0 && (
        <ul className="flex flex-wrap gap-1.5">
          {cohorts.map((id) => {
            const name =
              id === 'all' ? 'Everyone' : (cohortNames.data?.find((cohort) => cohort.id === Number(id))?.name ?? `Cohort ${id}`)
            return (
              <li key={id} className="flex h-8 items-center rounded-md border border-line pl-2.5">
                {name}
                <IconButton
                  size="sm"
                  label={`Remove breakdown by ${name}`}
                  icon={<X size={12} aria-hidden />}
                  onClick={() => onChange(withCohorts(value, cohorts.filter((other) => other !== id)))}
                />
              </li>
            )
          })}
        </ul>
      )}
      {adding ? (
        <div className="w-full max-w-72">
          <KeyPicker
            teamId={teamId}
            types={types}
            label="Break down by"
            placeholder={types.includes('cohort') ? 'Property or cohort' : 'Property'}
            filter={null}
            defaultOpen
            accept={isPossible}
            {...(eventNames && { eventNames })}
            onPick={add}
          />
        </div>
      ) : (
        hasRoom && (
          <Button
            size="sm"
            variant="ghost"
            icon={items.length + cohorts.length === 0 ? <Split size={14} aria-hidden /> : <Plus size={14} aria-hidden />}
            onClick={() => setAdding(true)}
          >
            {cohorts.length > 0 ? 'Add cohort' : 'Add breakdown'}
          </Button>
        )
      )}
      {items.length > 0 && <Limit value={value} onChange={onChange} />}
    </div>
  )
}

const labelOf = ({ property, type }: Breakdown) => (type === 'hogql' ? property : propertyLabel(property, type))

const isSame = (a: Breakdown, b: Breakdown) =>
  a.property === b.property && a.type === b.type && a.group_type_index === b.group_type_index

function fromFilter(filter: PropertyFilter): Breakdown | null {
  if (filter.type === 'feature') return { property: filter.key, type: 'event' }
  if (filter.type === 'event' || filter.type === 'person' || filter.type === 'session' || filter.type === 'event_metadata' || filter.type === 'element' || filter.type === 'hogql') {
    return { property: filter.key, type: filter.type }
  }
  if (filter.type === 'group') return { property: filter.key, type: 'group', group_type_index: filter.group_type_index }
  return null
}

function Limit({ value, onChange }: Pick<BreakdownPickerProps, 'value' | 'onChange'>) {
  const [text, setText] = useState(String(value.breakdown_limit ?? DEFAULT_LIMIT))
  const isValid = (next: string) => /^\d+$/.test(next) && Number(next) >= 1 && Number(next) <= 1000
  return (
    <label className="flex items-center gap-2 text-muted">
      Show at most
      <span className="w-16">
        <Input
          inputMode="numeric"
          aria-invalid={!isValid(text) || undefined}
          value={text}
          onValueChange={(next) => {
            setText(next)
            if (isValid(next)) onChange({ ...value, breakdown_limit: Number(next) })
          }}
        />
      </span>
      values
    </label>
  )
}
