import { useQuery } from '@tanstack/react-query'
import { Plus, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { describeFilter, PropertyFilterEditor } from '@/components/property-filter'
import { useCohortChoices, usePropertyDefinitions } from '@/components/property-filter/api'
import { withOperator } from '@/components/property-filter/filter'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { OPERATORS, operatorsFor } from '@/components/property-filter/operators'
import { ValueEditor } from '@/components/property-filter/value-editor'
import { Select } from '@/components/select'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { actionQuery } from '@/features/actions/api'
import { useSettled } from '@/lib/use-settled'

import { cohortQuery } from './api'
import {
  type Behaviour,
  type BehaviourCriterion,
  BEHAVIOURS,
  type CohortCriterion,
  type Criterion,
  type Group,
  type Groups,
  newCriterion,
  type PersonCriterion,
  problemOf,
  rolling,
  type Unit,
  withBehaviour,
} from './criteria'

const KINDS = [
  { value: 'person', label: 'have a property' },
  { value: 'not:person', label: 'do not have a property' },
  { value: 'cohort', label: 'are in a cohort' },
  { value: 'not:cohort', label: 'are not in a cohort' },
  ...Object.entries(BEHAVIOURS).flatMap(([value, { is, not }]) => [
    { value, label: is },
    { value: `not:${value}`, label: not },
  ]),
]

const UNITS: { value: Unit; label: string }[] = [
  { value: 'hour', label: 'hours' },
  { value: 'day', label: 'days' },
  { value: 'week', label: 'weeks' },
  { value: 'month', label: 'months' },
  { value: 'year', label: 'years' },
]
const PERIODS = UNITS.filter(({ value }) => value !== 'hour')

const COUNTS = [
  { value: 'gte', label: 'at least' },
  { value: 'lte', label: 'at most' },
  { value: 'exact', label: 'exactly' },
  { value: 'gt', label: 'more than' },
  { value: 'lt', label: 'less than' },
] as const

interface CriteriaEditorProps {
  teamId: number
  groups: Groups
  onChange: (groups: Groups) => void
  /** The cohort that is edited, which cannot be part of itself. */
  cohortId?: number
}

/** Edits who belongs to a cohort. Rows can be unfinished: see `isReady`. */
export function CriteriaEditor({ teamId, groups, onChange, cohortId }: CriteriaEditorProps) {
  const replace = (index: number, group: Group) => onChange({ ...groups, values: groups.values.with(index, group) })
  return (
    <div className="flex flex-col items-start gap-3">
      {groups.values.length > 1 && (
        <Join label="People must match" value={groups.type} onChange={(type) => onChange({ ...groups, type })} unit="group" />
      )}
      {groups.values.map((group, index) => (
        <section
          key={index}
          aria-label={`Group ${index + 1}`}
          className="flex w-full flex-col items-start gap-3 rounded-md border border-line p-3"
        >
          <div className="flex w-full items-center justify-between gap-2">
            <Join
              label="People who match"
              value={group.type}
              onChange={(type) => replace(index, { ...group, type })}
              unit="criterion"
            />
            <IconButton
              label={`Remove group ${index + 1}`}
              icon={<X size={14} aria-hidden />}
              onClick={() => onChange({ ...groups, values: groups.values.toSpliced(index, 1) })}
            />
          </div>
          <ul className="flex w-full flex-col divide-y divide-line">
            {group.values.map((criterion, place) => (
              <li key={place} aria-label={`Criterion ${place + 1}`} className="flex items-start gap-2 py-3 first:pt-0">
                <CriterionRow
                  teamId={teamId}
                  criterion={criterion}
                  cohortId={cohortId}
                  onChange={(next) => replace(index, { ...group, values: group.values.with(place, next) })}
                />
                <IconButton
                  label={`Remove criterion ${place + 1}`}
                  icon={<X size={14} aria-hidden />}
                  onClick={() => replace(index, { ...group, values: group.values.toSpliced(place, 1) })}
                />
              </li>
            ))}
          </ul>
          <Button
            size="sm"
            variant="ghost"
            icon={<Plus size={14} aria-hidden />}
            onClick={() => replace(index, { ...group, values: [...group.values, newCriterion()] })}
          >
            Add criterion
          </Button>
        </section>
      ))}
      <Button
        size="sm"
        icon={<Plus size={14} aria-hidden />}
        onClick={() => onChange({ ...groups, values: [...groups.values, { type: 'AND', values: [newCriterion()] }] })}
      >
        Add group
      </Button>
    </div>
  )
}

function Join({
  label,
  unit,
  value,
  onChange,
}: {
  label: string
  unit: 'group' | 'criterion'
  value: 'AND' | 'OR'
  onChange: (value: 'AND' | 'OR') => void
}) {
  const many = unit === 'group' ? 'groups' : 'criteria'
  return (
    <div className="flex items-center gap-2">
      <span className="text-muted">{label}</span>
      <Select
        inline
        aria-label={label}
        options={[
          { value: 'AND', label: `all ${many}` },
          { value: 'OR', label: `any ${unit}` },
        ]}
        value={value}
        onChange={onChange}
      />
    </div>
  )
}

interface RowProps<C> {
  teamId: number
  criterion: C
  onChange: (criterion: C) => void
}

function CriterionRow({ teamId, criterion, onChange, cohortId }: RowProps<Criterion> & { cohortId: number | undefined }) {
  if (criterion.type === 'person_metadata') {
    return (
      <span className="flex min-h-8 min-w-0 flex-1 items-center rounded-md bg-sunken px-2.5 font-mono text-xs wrap-anywhere">
        {describeFilter(criterion)}
      </span>
    )
  }
  // Old filters say it with the operator.
  const isNegated = criterion.negation === true || (criterion.type === 'cohort' && criterion.operator === 'not_in')
  const kind = criterion.type === 'behavioral' ? criterion.value : criterion.type
  const pick = (value: string) => {
    const negation = value.startsWith('not:')
    const next = value.replace('not:', '')
    let made: Criterion
    if (next === kind) {
      const { negation: _, ...rest } = criterion
      made = rest
      if (made.type === 'cohort') delete made.operator
    } else if (next === 'person') made = { type: 'person', key: '', operator: 'exact' }
    else if (next === 'cohort') made = { type: 'cohort', key: 'id', value: null }
    else {
      const { negation: _, ...rest } = withBehaviour(criterion, next as Behaviour)
      made = rest
    }
    onChange(negation ? { ...made, negation } : made)
  }
  const problem = problemOf(criterion)
  return (
    <div className="flex min-w-0 flex-1 flex-col gap-2">
      <div className="max-w-80">
        <Select
          aria-label="People who"
          options={KINDS}
          value={isNegated ? `not:${kind}` : kind}
          onChange={pick}
        />
      </div>
      {criterion.type === 'person' && <PersonRow teamId={teamId} criterion={criterion} onChange={onChange} />}
      {criterion.type === 'cohort' && (
        <CohortRow teamId={teamId} criterion={criterion} onChange={onChange} except={cohortId} />
      )}
      {criterion.type === 'behavioral' && <BehaviourRow teamId={teamId} criterion={criterion} onChange={onChange} />}
      {problem !== undefined && <p className="text-xs text-muted">{problem}</p>}
    </div>
  )
}

function PersonRow({ teamId, criterion, onChange }: RowProps<PersonCriterion>) {
  const { negation } = criterion
  const found = usePropertyDefinitions(teamId, 'person', criterion.key, null, criterion.key !== '')
  const kind = found.data?.find(({ name }) => name === criterion.key)?.property_type ?? null
  const operator = criterion.operator || 'exact'
  const known = operatorsFor(kind, criterion.key)
  const operators = known.includes(operator) ? known : [operator, ...known]
  const keep = negation ? { negation } : {}
  return (
    <div className="grid min-w-0 gap-1.5 sm:justify-start sm:grid-cols-[minmax(8rem,14rem)_auto_minmax(8rem,24rem)]">
      <KeyPicker
        teamId={teamId}
        types={['person']}
        placeholder="Property"
        filter={criterion.key === '' ? null : { ...criterion, operator }}
        onPick={(filter) => {
          if (filter.type === 'person') onChange({ type: 'person', key: filter.key, operator: filter.operator, ...keep })
        }}
      />
      {criterion.key !== '' && (
        <>
          <Select
            aria-label="Condition"
            options={operators.map((value) => ({ value, label: OPERATORS[value].label }))}
            value={operator}
            onChange={(next) => onChange(withOperator({ ...criterion, operator }, next))}
          />
          <ValueEditor
            key={`${criterion.key} ${OPERATORS[operator].input}`}
            teamId={teamId}
            filter={{ ...criterion, operator }}
            kind={kind}
            onChange={(value) => onChange({ ...criterion, operator, value })}
          />
        </>
      )}
    </div>
  )
}

function CohortRow({
  teamId,
  criterion,
  onChange,
  except,
}: RowProps<CohortCriterion> & { except: number | undefined }) {
  const [search, setSearch] = useState('')
  const choices = useCohortChoices(teamId, useSettled(search.trim()))
  const id = criterion.value === null ? null : Number(criterion.value)
  const current = useQuery({ ...cohortQuery(teamId, id ?? 0), enabled: id !== null })
  return (
    <div className="max-w-80">
      <Combobox
        aria-label="Cohort"
        placeholder="Choose a cohort"
        searchPlaceholder="Search cohorts"
        options={(choices.data ?? [])
          .filter((cohort) => cohort.id !== except)
          .map((cohort) => ({ value: String(cohort.id), label: cohort.name }))}
        value={id === null ? null : String(id)}
        valueLabel={current.data?.name ?? `Cohort ${id}`}
        onChange={(value) => onChange({ ...criterion, value: Number(value) })}
        onSearch={setSearch}
        loading={choices.isLoading}
      />
    </div>
  )
}

function Subject({
  teamId,
  label,
  id,
  type,
  onChange,
}: {
  teamId: number
  label: string
  id: string | number | undefined
  type: 'events' | 'actions' | undefined
  onChange: (id: string | number, type: 'events' | 'actions') => void
}) {
  const isAction = type === 'actions' && id !== undefined && id !== ''
  const action = useQuery({ ...actionQuery(teamId, Number(id)), enabled: isAction })
  let value: Entity | null = null
  if (isAction) value = { type: 'action', id: Number(id), name: action.data?.name ?? `Action ${id}` }
  else if (id !== undefined && id !== '') value = { type: 'event', event: String(id) }
  return (
    <div className="max-w-80">
      <EventPicker
        teamId={teamId}
        aria-label={label}
        onlyNamed
        value={value}
        onChange={(entity) =>
          entity.type === 'action' ? onChange(entity.id, 'actions') : onChange(entity.event ?? '', 'events')
        }
      />
    </div>
  )
}

function NumberInput({
  label,
  value,
  onChange,
}: {
  label: string
  value: number | string | undefined
  onChange: (value: number | string) => void
}) {
  return (
    <span className="inline-block w-20">
      <Input
        aria-label={label}
        type="number"
        min={1}
        step={1}
        value={String(value ?? '')}
        // An empty box stays empty, and is no 0.
        onValueChange={(text) => onChange(text === '' ? '' : Number(text))}
      />
    </span>
  )
}

function BehaviourRow({ teamId, criterion, onChange }: RowProps<BehaviourCriterion>) {
  const { value: kind } = criterion
  const edit = (change: Partial<BehaviourCriterion>) => onChange({ ...criterion, ...change })
  const line = 'flex flex-wrap items-center gap-2'
  const isCounted = kind === 'performed_event_multiple' || kind === 'performed_event_regularly'
  const isCompared = kind === 'stopped_performing_event' || kind === 'restarted_performing_event'
  const count = (
    <div className={line}>
      <Select
        inline
        aria-label="Number of times: how to compare"
        options={COUNTS}
        value={criterion.operator === 'eq' ? 'exact' : (criterion.operator ?? 'exact')}
        onChange={(operator) => edit({ operator })}
      />
      <NumberInput
        label="Number of times"
        value={criterion.operator_value}
        onChange={(operator_value) => edit({ operator_value })}
      />
      <span className="text-muted">times{kind === 'performed_event_regularly' && ' in each period'}</span>
    </div>
  )
  const first = (label: string, units = UNITS) => (
    <>
      <NumberInput label={label} value={criterion.time_value} onChange={(time_value) => edit({ time_value })} />
      <Select
        inline
        aria-label={`${label}: unit`}
        options={units}
        value={criterion.time_interval ?? 'day'}
        onChange={(time_interval) => edit({ time_interval })}
      />
    </>
  )
  const second = (label: string) => (
    <>
      <NumberInput
        label={label}
        value={criterion.seq_time_value}
        onChange={(seq_time_value) => edit({ seq_time_value })}
      />
      <Select
        inline
        aria-label={`${label}: unit`}
        options={UNITS}
        value={criterion.seq_time_interval ?? 'day'}
        onChange={(seq_time_interval) => edit({ seq_time_interval })}
      />
    </>
  )
  return (
    <>
      <Subject
        teamId={teamId}
        label="Event or action"
        id={criterion.key}
        type={criterion.event_type}
        onChange={(key, event_type) => edit({ key, event_type })}
      />
      <PropertyFilterEditor
        teamId={teamId}
        types={['event']}
        filters={criterion.event_filters ?? []}
        onChange={(event_filters) => edit({ event_filters })}
        addLabel="Filter the events"
      />
      {isCounted && count}
      {kind === 'performed_event_regularly' && (
        <>
          <div className={line}>
            <span className="text-muted">where a period is</span>
            {first('Length of a period', PERIODS)}
          </div>
          <div className={line}>
            <span className="text-muted">in at least</span>
            <NumberInput
              label="Periods that match"
              value={criterion.min_periods}
              onChange={(min_periods) => edit({ min_periods })}
            />
            <span className="text-muted">of the last</span>
            <NumberInput
              label="Periods in all"
              value={criterion.total_periods}
              onChange={(total_periods) => edit({ total_periods })}
            />
            <span className="text-muted">periods</span>
          </div>
        </>
      )}
      {isCompared && (
        <div className={line}>
          <span className="text-muted">
            {kind === 'stopped_performing_event' ? 'done in the last' : 'done before, but not in the last'}
          </span>
          {first('Whole period')}
          <span className="text-muted">
            {kind === 'stopped_performing_event' ? 'but not in the last' : 'until it was done in the last'}
          </span>
          {second('Recent period')}
        </div>
      )}
      {!isCompared && kind !== 'performed_event_regularly' && (
        <div>
          <DateRangePicker
            label="Period"
            value={{
              date_from: criterion.explicit_datetime ?? rolling(criterion) ?? '-30d',
              date_to: criterion.explicit_datetime_to ?? null,
            }}
            onChange={({ date_from, date_to }) => {
              const { time_value: _v, time_interval: _i, explicit_datetime_to: _t, ...rest } = criterion
              onChange({
                ...rest,
                explicit_datetime: date_from ?? 'all',
                ...(date_to !== null && { explicit_datetime_to: date_to }),
              })
            }}
          />
        </div>
      )}
      {kind === 'performed_event_sequence' && (
        <>
          <span className="text-muted">and then</span>
          <Subject
            teamId={teamId}
            label="Event or action after it"
            id={criterion.seq_event}
            type={criterion.seq_event_type}
            onChange={(seq_event, seq_event_type) => edit({ seq_event, seq_event_type })}
          />
          <div className={line}>
            <span className="text-muted">within</span>
            {second('Time between')}
          </div>
        </>
      )}
    </>
  )
}
