import { useState } from 'react'

import { Input } from '@/components/field'
import { PropertyFilterEditor } from '@/components/property-filter'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { Select } from '@/components/select'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { Switch } from '@/components/switch'

import { AggregationSetting, type EditorProps, Goals, NumberBox, Section, Setting } from './parts'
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
const VIEWS = [
  { value: 'ActionsTable', label: 'Table' },
  { value: 'ActionsLineGraph', label: 'Lines' },
]

/** PostHog's names. Without one it is the table. */
const ON_DASHBOARDS = [
  { value: 'table_only', label: 'Table' },
  { value: 'graph_only', label: 'Lines' },
  { value: 'all', label: 'Lines and table' },
]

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
      <PropertyFilterEditor teamId={teamId} filters={filters} onChange={(properties) => onChange(without({ ...entity, properties: properties.length > 0 ? properties : undefined }))} />
    </div>
  )
}

export function RetentionSettings(props: EditorProps) {
  const { teamId, query, onChange } = props
  const filter = query.retentionFilter ?? {}
  const change = (next: Partial<RetentionFilter>) => onChange({ ...query, retentionFilter: without({ ...filter, ...next }) })
  const isRolling = filter.timeWindowMode === ROLLING
  const amount = filter.aggregationType === 'sum' || filter.aggregationType === 'avg' ? filter.aggregationType : 'count'
  const isPerson = filter.aggregationPropertyType === 'person'
  const display = filter.display === 'ActionsLineGraph' ? 'ActionsLineGraph' : 'ActionsTable'
  return (
    <>
      <Section title="People who did">
        <EntityEditor teamId={teamId} label="First event" entity={filter.targetEntity} onChange={(targetEntity) => change({ targetEntity })} />
        <Select aria-label="When people count" options={TYPES} value={filter.retentionType ?? 'retention_first_time'} onChange={(retentionType) => change({ retentionType })} />
      </Section>
      <Section title="And came back to do">
        <EntityEditor teamId={teamId} label="Event of coming back" entity={filter.returningEntity} onChange={(returningEntity) => change({ returningEntity })} />
      </Section>
      <Section title="Counting">
        <Setting label="Look at">
          <NumberBox label="Number of periods" min={1} max={MAX_PERIODS} value={filter.totalIntervals ?? 8} onChange={(totalIntervals) => change({ totalIntervals })} />
          <Select inline aria-label="Length of a period" options={PERIODS} value={filter.period ?? 'Day'} onChange={(period) => change({ period })} />
        </Setting>
        <Brackets sizes={filter.retentionCustomBrackets ?? []} unit={filter.period ?? 'Day'} onChange={(retentionCustomBrackets) => change({ retentionCustomBrackets })} />
        <AggregationSetting {...props} />
        <Setting label="Show">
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
        {!sumsProperty(filter) && (
          <>
            <Setting label="Came back means">
              <NumberBox
                label="Least number of events"
                min={1}
                max={1000}
                value={filter.minimumOccurrences ?? 1}
                onChange={(least) => change({ minimumOccurrences: least === 1 ? undefined : least })}
              />
              <span className="text-muted">or more events in the period</span>
            </Setting>
            <Setting label="Periods begin">
              <Select
                inline
                aria-label="When periods begin"
                options={WINDOWS}
                value={isRolling ? ROLLING : 'strict_calendar_dates'}
                onChange={(value) => change(value === ROLLING ? { timeWindowMode: value, cumulative: undefined } : { timeWindowMode: undefined })}
              />
            </Setting>
            {!isRolling && (
              <Switch
                label="Count who came back then or later"
                checked={filter.cumulative ?? false}
                onChange={(on) => change({ cumulative: on || undefined })}
              />
            )}
          </>
        )}
        <Setting label="Percentages">
          <Select inline aria-label="What percentages mean" options={REFERENCES} value={filter.retentionReference ?? 'total'} onChange={(retentionReference) => change({ retentionReference })} />
        </Setting>
        <Setting label="Average">
          <Select inline aria-label="Average" options={MEANS} value={filter.meanRetentionCalculation === 'weighted' ? 'weighted' : 'simple'} onChange={(meanRetentionCalculation) => change({ meanRetentionCalculation })} />
        </Setting>
        <Setting label="View">
          <Select inline aria-label="View of retention" options={VIEWS} value={display} onChange={(value) => change({ display: value === 'ActionsTable' ? undefined : value })} />
        </Setting>
        <Setting label="On dashboards">
          <Select
            inline
            aria-label="View of retention on dashboards"
            options={ON_DASHBOARDS}
            value={filter.dashboardDisplay ?? 'table_only'}
            onChange={(value) => change({ dashboardDisplay: value === 'table_only' ? undefined : value })}
          />
        </Setting>
        <Setting label="Count from">
          <Select inline aria-label="Number of the first period" options={[0, 1].map((n) => ({ value: String(n), label: `${filter.period ?? 'Day'} ${n}` }))} value={String(filter.cohortLabelStartIndex ?? 0)} onChange={(value) => change({ cohortLabelStartIndex: Number(value) || undefined })} />
        </Setting>
        {display === 'ActionsLineGraph' && (
          <>
            <Setting label="Show">
              <Select inline aria-label="Periods in the chart" options={[{ value: ALL_PERIODS, label: 'All periods' }, ...periodNames(filter).map((label, index) => ({ value: String(index), label: `Only ${label}` }))]} value={String(filter.selectedInterval ?? ALL_PERIODS)} onChange={(value) => change({ selectedInterval: value === ALL_PERIODS ? undefined : Number(value) })} />
            </Setting>
            {typeof filter.selectedInterval !== 'number' && Object.keys(query.breakdownFilter ?? {}).length === 0 && (
              <Switch label="Line with the average" checked={filter.showMeanLine ?? false} onChange={(on) => change({ showMeanLine: on || undefined })} />
            )}
            <Switch label="Trend lines" checked={filter.showTrendLines ?? false} onChange={(on) => change({ showTrendLines: on || undefined })} />
          </>
        )}
        {display === 'ActionsLineGraph' && <Goals goals={filter.goalLines ?? []} onChange={(goals) => change({ goalLines: goals.length > 0 ? goals : undefined })} />}
      </Section>
    </>
  )
}

const ALL_PERIODS = 'all'
const MAX_PERIODS = 100

/** As the chart names them: "Day 0", or "Day 2-4" for periods of different lengths. */
function periodNames({ period = 'Day', totalIntervals = 8, retentionCustomBrackets: sizes, cohortLabelStartIndex: start = 0 }: RetentionFilter): string[] {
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
