import { useState } from 'react'

import { useSettled } from '@/lib/use-settled'

import { MultiCombobox } from '../combobox'
import { Input } from '../field'
import { Select } from '../select'
import { iconKindOf, ValueIcon } from '../value-icon'
import { hasValues, usePropertyValues } from './api'
import type { CohortFilter, FilterValue, OtherFilter, PropertyFilter } from './filter'
import { OPERATORS, type PropertyKind } from './operators'

type ValueFilter = Exclude<PropertyFilter, OtherFilter | CohortFilter>

interface ValueEditorProps {
  teamId: number
  filter: ValueFilter
  kind: PropertyKind | null
  onChange: (value: FilterValue) => void
  /** Offers only values that these events had. */
  eventNames?: readonly string[] | undefined
}

const BOOLEANS = [
  { value: 'true', label: 'true' },
  { value: 'false', label: 'false' },
]

const asText = (value: FilterValue | undefined) =>
  value === undefined || value === null || Array.isArray(value) ? '' : String(value)

/** Parts of a recording and of the console that have only a few values. */
const CHOICES: Record<string, { value: string; label: string }[]> = {
  'recording snapshot_source': [
    { value: 'web', label: 'Web' },
    { value: 'mobile', label: 'Mobile' },
  ],
  'log_entry level': ['info', 'warn', 'error'].map((value) => ({ value, label: value })),
}

export function ValueEditor({ teamId, filter, kind, onChange, eventNames }: ValueEditorProps) {
  const operator = OPERATORS[filter.operator]
  // "Contains" can be stored with several texts, of which one has to be there.
  const input = operator.input === 'text' && Array.isArray(filter.value) ? 'many' : operator.input
  switch (input) {
    case 'none':
    case 'cohort':
      return null
    case 'many': {
      const choices = CHOICES[`${filter.type} ${filter.key}`]
      if (choices) {
        const chosen = Array.isArray(filter.value) ? filter.value.map(String) : filter.value === undefined || filter.value === null ? [] : [String(filter.value)]
        return <MultiCombobox aria-label="Values" placeholder="Value" options={choices} values={chosen} onChange={onChange} />
      }
      if (kind === 'Boolean') {
        const current = Array.isArray(filter.value) ? asText(filter.value[0]) : asText(filter.value)
        return (
          <Select
            aria-label="Value"
            options={BOOLEANS}
            {...(current !== '' && { value: current })}
            placeholder="true or false"
            onChange={(value) => onChange([value])}
          />
        )
      }
      return <ManyValues teamId={teamId} filter={filter} onChange={onChange} eventNames={eventNames} />
    }
    case 'number':
      return <NumberInput label="Value" value={asText(filter.value)} onChange={onChange} />
    case 'range': {
      const [low = '', high = ''] = Array.isArray(filter.value) ? filter.value : []
      return (
        <div className="flex items-center gap-2">
          <NumberInput label="From" value={String(low)} onChange={(value) => onChange([value, high])} />
          <span className="text-muted">and</span>
          <NumberInput label="To" value={String(high)} onChange={(value) => onChange([low, value])} />
        </div>
      )
    }
    case 'date':
      return <DateValue value={asText(filter.value)} onChange={onChange} />
    case 'flag':
      return (
        <Input
          aria-label="Value"
          placeholder="true, false or a variant"
          value={asText(filter.value)}
          onValueChange={(value) => onChange(value === 'true' ? true : value === 'false' ? false : value)}
        />
      )
    case 'text':
      return (
        <Input
          aria-label="Value"
          placeholder="Value"
          mono={filter.operator === 'regex' || filter.operator === 'not_regex'}
          value={asText(filter.value)}
          onValueChange={onChange}
        />
      )
  }
}

/** Keeps what was typed, such as `1.`, and reports a number as soon as it is one. */
function NumberInput({ label, value, onChange }: { label: string; value: string; onChange: (value: number | '') => void }) {
  const [text, setText] = useState(value)
  const shown = text.trim() !== '' && Number(text) === Number(value) ? text : value === '' ? text : value
  const invalid = shown.trim() !== '' && !Number.isFinite(Number(shown))
  return (
    <Input
      aria-label={label}
      aria-invalid={invalid || undefined}
      inputMode="decimal"
      placeholder="0"
      value={shown}
      onValueChange={(next) => {
        setText(next)
        onChange(next.trim() === '' || !Number.isFinite(Number(next)) ? '' : Number(next))
      }}
    />
  )
}

function ManyValues({ teamId, filter, onChange, eventNames }: Omit<ValueEditorProps, 'kind'>) {
  const [search, setSearch] = useState('')
  const deferred = useSettled(search)
  const groupTypeIndex = filter.type === 'group' ? filter.group_type_index : null
  const values = usePropertyValues(teamId, { type: filter.type, key: filter.key, groupTypeIndex }, deferred, true, eventNames)
  const { value } = filter
  const picture = iconKindOf(filter.key)
  const stored = Array.isArray(value) ? value : value === undefined || value === null ? [] : [value]
  return (
    <MultiCombobox
      aria-label="Values"
      placeholder="Value"
      allowCustom
      options={(values.data ?? []).map((value) => ({ value, label: value === '' ? '(empty)' : value }))}
      values={stored.map(String)}
      // Numbers and booleans that were there stay what they are.
      onChange={(next) => onChange(next.map((text) => stored.find((item) => String(item) === text) ?? text))}
      onSearch={setSearch}
      {...(picture && { iconOf: (one: string) => <ValueIcon kind={picture} value={one} /> })}
      loading={values.isLoading}
      {...(hasValues(filter.type, filter.key) && {
        refresh: {
          title: filter.type === 'person' || filter.type === 'group' ? 'Suggested values' : 'Suggested values (last 7 days)',
          label: 'Refresh values',
          isRunning: values.isFetching,
          run: () => void values.refetch(),
        },
      })}
    />
  )
}

/** A date, or a time before now such as `-7d`. */
function DateValue({ value, onChange }: { value: string; onChange: (value: string) => void }) {
  const match = /^-(\d+)([hdwmy])$/.exec(value)
  const [lastMode, setMode] = useState<'date' | 'relative'>('date')
  const [lastCount, setCount] = useState('')
  const [lastUnit, setUnit] = useState('d')
  // What was typed counts only as long as it makes no date: this box can get another filter.
  const mode = value === '' ? lastMode : value.startsWith('-') ? 'relative' : 'date'
  const count = match?.[1] ?? (value === '' ? lastCount : '')
  const unit = match?.[2] ?? lastUnit
  const relative = (nextCount: string, nextUnit: string) => {
    setCount(nextCount)
    setUnit(nextUnit)
    onChange(/^[1-9]\d*$/.test(nextCount) ? `-${nextCount}${nextUnit}` : '')
  }
  return (
    <div className="flex items-center gap-2">
      <Select
        aria-label="Kind of date"
        inline
        options={[
          { value: 'date', label: 'date' },
          { value: 'relative', label: 'time ago' },
        ]}
        value={mode}
        onChange={(next) => {
          setMode(next)
          onChange('')
          setCount('')
        }}
      />
      {mode === 'date' ? (
        <Input aria-label="Date" type="date" value={value.slice(0, 10)} onValueChange={onChange} />
      ) : (
        <>
          <Input
            aria-label="Amount"
            inputMode="numeric"
            placeholder="7"
            value={count}
            onValueChange={(next) => relative(next, unit)}
          />
          <Select
            aria-label="Unit"
            inline
            options={[
              { value: 'h', label: 'hours ago' },
              { value: 'd', label: 'days ago' },
              { value: 'w', label: 'weeks ago' },
              { value: 'm', label: 'months ago' },
              { value: 'y', label: 'years ago' },
            ]}
            value={unit}
            onChange={(next) => relative(count, next)}
          />
        </>
      )}
    </div>
  )
}
