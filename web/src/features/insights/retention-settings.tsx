import { useState } from 'react'

import { Input } from '@/components/field'
import { FilterBar } from '@/components/filter-bar'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { Select } from '@/components/select'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { Switch } from '@/components/switch'
import type { TaxonomicGroup } from '@/components/taxonomic-picker'
import { eventLabel } from '@/lib/labels'

import { AggregationSetting, type EditorProps, Labelled, NumberBox, Section, Setting } from './parts'
import { type RetentionEntity, type RetentionFilter, sumsProperty, without } from './query'

const TYPES = [
  { value: 'retention_first_time', label: 'for the first time' },
  { value: 'retention_first_ever_occurrence', label: 'for the first time, and it fits the filters' },
  { value: 'retention_recurring', label: 'again and again' },
]
const PERIODS = ['Hour', 'Day', 'Week', 'Month'].map((value) => ({ value, label: `${value.toLowerCase()}s` }))
const REFERENCES = [
  { value: 'total', label: 'Share of the whole group' },
  { value: 'previous', label: 'Share of the period before' },
]
const MEANS = [
  { value: 'simple', label: 'Every group counts the same' },
  { value: 'weighted', label: 'Large groups count more' },
  { value: 'none', label: 'No average' },
]
const AMOUNTS = [
  { value: 'count', label: 'People who came back' },
  { value: 'sum', label: 'Sum of a property' },
  { value: 'avg', label: 'Average of a property' },
]
const ROLLING = '24_hour_windows'
const WINDOWS = [
  { value: 'strict_calendar_dates', label: 'By the calendar', description: 'A day ends at midnight.' },
  { value: ROLLING, label: 'From the first event', description: 'A day ends 24 hours after the first event of the person.' },
]

const SOURCES: TaxonomicGroup[] = ['event_properties', 'person_properties', 'group_properties', 'session_properties', 'cohorts', 'elements', 'sql']

const toEntity = (entity: RetentionEntity | undefined): Entity =>
  entity?.type === 'actions'
    ? { type: 'action', id: Number(entity.id), name: entity.name ?? `Action ${entity.id}` }
    : { type: 'event', event: entity?.id === null || entity?.id === undefined ? null : String(entity.id) }

function EntityEditor({ teamId, label, entity, onChange }: { teamId: number; label: string; entity: RetentionEntity | undefined; onChange: (entity: RetentionEntity) => void }) {
  const filters = entity?.properties ?? []
  return (
    <div role="group" aria-label={label} className="flex flex-col gap-2">
      <EventPicker
        teamId={teamId}
        aria-label={label}
        value={toEntity(entity)}
        onChange={(next) =>
          onChange({
            ...(filters.length > 0 && { properties: filters }),
            ...(next.type === 'action'
              ? { id: next.id, name: next.name, type: 'actions' }
              : { id: next.event, name: next.event, type: 'events' }),
          })
        }
      />
      <FilterBar groups={SOURCES} filters={filters} eventNames={entity?.type === 'events' && typeof entity.id === 'string' ? [entity.id] : []} onChange={(properties) => onChange(without({ ...entity, properties: properties.length > 0 ? properties : undefined }))} />
    </div>
  )
}

const useRetention = ({ query, onChange }: EditorProps) => {
  const filter = query.retentionFilter ?? {}
  return { filter, change: (next: Partial<RetentionFilter>) => onChange({ ...query, retentionFilter: without({ ...filter, ...next }) }) }
}

/** Who counts, what they do first, and what coming back means. */
export function RetentionCondition(props: EditorProps) {
  const { teamId } = props
  const { filter, change } = useRetention(props)
  const isRolling = filter.timeWindowMode === ROLLING
  return (
    <Section title="Retention condition" summary={`${eventLabel(filter.targetEntity?.name ?? 'All events')}, then ${eventLabel(filter.returningEntity?.name ?? 'All events')}`}>
      <AggregationSetting {...props} />
      <Labelled label="Who performed">
        <EntityEditor teamId={teamId} label="First event" entity={filter.targetEntity} onChange={(targetEntity) => change({ targetEntity })} />
        <Select aria-label="When people count" options={TYPES} value={filter.retentionType ?? 'retention_first_time'} onChange={(retentionType) => change({ retentionType })} />
      </Labelled>
      <Labelled label="And then came back to perform">
        <EntityEditor teamId={teamId} label="Event of coming back" entity={filter.returningEntity} onChange={(returningEntity) => change({ returningEntity })} />
        {!sumsProperty(filter) && (
          <div className="flex flex-wrap items-center gap-2">
            <NumberBox label="Least number of events" min={1} max={1000} value={filter.minimumOccurrences ?? 1} onChange={(least) => change({ minimumOccurrences: least === 1 ? undefined : least })} />
            <span className="text-muted">or more times</span>
            {!isRolling && (
              <Select
                inline
                aria-label="On or after"
                options={SINCE}
                value={filter.cumulative ? 'after' : 'on'}
                onChange={(value) => change({ cumulative: value === 'after' || undefined })}
              />
            )}
          </div>
        )}
      </Labelled>
      <Labelled label="Within the next">
        <div className="flex flex-wrap items-center gap-2">
          <NumberBox label="Number of periods" min={1} max={MAX_PERIODS} value={filter.totalIntervals ?? 8} onChange={(totalIntervals) => change({ totalIntervals })} />
          <Select inline aria-label="Length of a period" options={PERIODS} value={filter.period ?? 'Day'} onChange={(period) => change({ period })} />
        </div>
      </Labelled>
      <Brackets sizes={filter.retentionCustomBrackets ?? []} unit={filter.period ?? 'Day'} onChange={(retentionCustomBrackets) => change({ retentionCustomBrackets })} />
    </Section>
  )
}

const SINCE = [
  { value: 'on', label: 'on that period' },
  { value: 'after', label: 'on or after that period' },
]

/** How the numbers are calculated. */
export function RetentionOptions(props: EditorProps) {
  const { teamId } = props
  const { filter, change } = useRetention(props)
  const isRolling = filter.timeWindowMode === ROLLING
  const amount = filter.aggregationType === 'sum' || filter.aggregationType === 'avg' ? filter.aggregationType : 'count'
  const isPerson = filter.aggregationPropertyType === 'person'
  return (
    <Section title="Calculation options" closed summary={[REFERENCES.find(({ value }) => value === (filter.retentionReference ?? 'total'))?.label, isRolling && '24 hour windows'].filter(Boolean).join(', ')}>
      <Setting label="Calculate as">
        <Select
          inline
          aria-label="What is shown"
          options={AMOUNTS}
          value={amount}
          onChange={(value) =>
            change(
              value === 'count'
                ? { aggregationType: undefined, aggregationProperty: undefined, aggregationPropertyType: undefined }
                : // The server adds up only by the calendar, and each period for itself.
                  { aggregationType: value, cumulative: undefined, timeWindowMode: undefined },
            )
          }
        />
        {amount !== 'count' && (
          <KeyPicker
            teamId={teamId}
            types={['event', 'person']}
            onlyNumbers
            label="Property that is added up"
            placeholder="Property with a number"
            filter={filter.aggregationProperty ? { type: isPerson ? 'person' : 'event', key: filter.aggregationProperty, operator: 'exact' } : null}
            onPick={({ type, key }) => change({ aggregationProperty: key, aggregationPropertyType: type === 'person' ? 'person' : 'event' })}
          />
        )}
      </Setting>
      {amount !== 'count' && !sumsProperty(filter) && <p className="text-xs text-muted">Until a property is chosen, people are counted.</p>}
      <Setting label="Relative to">
        <Select inline aria-label="What percentages mean" options={REFERENCES} value={filter.retentionReference ?? 'total'} onChange={(retentionReference) => change({ retentionReference })} />
      </Setting>
      <Setting label="Mean">
        <Select inline aria-label="Average" options={MEANS} value={filter.meanRetentionCalculation ?? 'simple'} onChange={(meanRetentionCalculation) => change({ meanRetentionCalculation })} />
      </Setting>
      {!sumsProperty(filter) && (
        <Setting label="Time window">
          <Select
            inline
            aria-label="When periods begin"
            options={WINDOWS}
            value={isRolling ? ROLLING : 'strict_calendar_dates'}
            onChange={(value) => change(value === ROLLING ? { timeWindowMode: value, cumulative: undefined } : { timeWindowMode: undefined })}
          />
        </Setting>
      )}
    </Section>
  )
}

const MAX_PERIODS = 100

/** As the chart names them: "Day 0", or "Day 2-4" for periods of different lengths. */
export function periodNames({ period = 'Day', totalIntervals = 8, retentionCustomBrackets: sizes, cohortLabelStartIndex: start = 0 }: RetentionFilter): string[] {
  // A stored query can ask for millions. The server refuses more than these.
  if (!sizes?.length) return Array.from({ length: Math.min(totalIntervals, MAX_PERIODS) }, (_, index) => `${period} ${index + start}`)
  let next = start + 1
  const names = sizes.map((size) => {
    const [first, last] = [next, next + size - 1]
    next = last + 1
    return `${period} ${first === last ? first : `${first}-${last}`}`
  })
  return [`${period} ${start}`, ...names]
}

interface BracketsProps {
  sizes: number[]
  unit: string
  onChange: (sizes: number[] | undefined) => void
}

const readSizes = (text: string) => text.split(/[\s,]+/).filter(Boolean).map(Number)

/** Periods of different lengths after the first one, such as day 1, days 2 to 4 and days 5 to 11. */
function Brackets({ sizes, unit, onChange }: BracketsProps) {
  const [draft, setDraft] = useState<string | null>(null)
  const [isOpen, setOpen] = useState(false)
  const isWrong = draft !== null && readSizes(draft).some((size) => !Number.isInteger(size) || size < 1 || size > 10_000)
  let first = 1
  const names = sizes.map((size) => {
    const last = first + size - 1
    const name = size === 1 ? String(first) : `${first}–${last}`
    first = last + 1
    return name
  })
  return (
    <>
      <Switch
        label="Periods of different lengths"
        checked={isOpen || sizes.length > 0}
        onChange={(on) => {
          setOpen(on)
          setDraft(null)
          onChange(on ? [1, 3, 7] : undefined)
        }}
      />
      {(isOpen || sizes.length > 0) && (
        <>
          <Input
            aria-label="Lengths of the periods"
            aria-invalid={isWrong || undefined}
            placeholder="1, 3, 7"
            value={draft ?? sizes.join(', ')}
            onValueChange={(text) => {
              setOpen(true)
              setDraft(text)
              const next = readSizes(text)
              if (next.every((size) => Number.isInteger(size) && size >= 1 && size <= 10_000)) onChange(next.length > 0 ? next : undefined)
            }}
            onBlur={() => setDraft(null)}
          />
          <p className="text-xs text-muted">
            {isWrong ? 'Write whole numbers from 1 to 10,000 with commas.' : names.length > 0 ? `${unit} 0, then ${unit.toLowerCase()} ${names.join(', ')}.` : 'Without lengths, all periods are equal.'}
          </p>
        </>
      )}
    </>
  )
}
