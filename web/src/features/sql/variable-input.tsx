import { type ReactNode, useMemo } from 'react'

import { useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { Combobox, type ComboboxOption, MultiCombobox } from '@/components/combobox'
import { Field, TextField } from '@/components/field'
import { Select } from '@/components/select'

import type { Variable } from './api'

type Plain = string | number | boolean
const isPlain = (value: unknown): value is Plain => ['string', 'number', 'boolean'].includes(typeof value)

/** A choice or a value as text. PostHog also has choices with a `value` and a `label`. */
function toText(value: unknown): string {
  if (value === null || value === undefined) return ''
  if (isPlain(value)) return String(value)
  const { value: inner, label } = value as { value?: unknown; label?: unknown }
  const text = inner ?? label
  return isPlain(text) ? String(text) : JSON.stringify(value)
}

/** More are of no use in a list. */
const MAX_CHOICES = 1000

/** The first column of each row, with its label in the second one. */
export function choicesOf(rows: readonly unknown[]): ComboboxOption[] {
  const found = new Map<string, ComboboxOption>()
  for (const row of rows) {
    const [value, label] = Array.isArray(row) ? (row as unknown[]) : [row]
    if (!isPlain(value)) continue
    const text = String(value)
    if (!found.has(text)) found.set(text, { value: text, label: isPlain(label) ? String(label) : text })
  }
  return [...found.values()].slice(0, MAX_CHOICES)
}

interface VariableInputProps {
  label: string
  /** `undefined` for one that the project does not have any more. */
  variable: Variable | undefined
  value: unknown
  onChange: (value: unknown) => void
}

/** Changes the value of one variable, for a query or for a whole dashboard. */
export function VariableInput({ label, variable, value, onChange }: VariableInputProps) {
  if (variable?.type === 'List') return <ListInput label={label} variable={variable} value={value} onChange={onChange} />
  if (variable?.type === 'Boolean') {
    return (
      <Field label={label}>
        <Select
          aria-label={label}
          options={[
            { value: 'true', label: 'Yes' },
            { value: 'false', label: 'No' },
          ]}
          value={toText(value)}
          placeholder="Pick a value"
          onChange={(next) => onChange(next === 'true')}
        />
      </Field>
    )
  }
  const text = toText(value)
  // A field for dates would show `-7d` or a time as empty.
  const isDate = variable?.type === 'Date' && /^(\d{4}-\d\d-\d\d)?$/.test(text)
  return (
    <TextField
      label={label}
      type={isDate ? 'date' : 'text'}
      inputMode={variable?.type === 'Number' ? 'decimal' : 'text'}
      value={text}
      onValueChange={(next) => {
        const isNumber = variable?.type === 'Number' && /^-?\d+(\.\d+)?$/.test(next) && String(Number(next)) === next
        onChange(isNumber ? Number(next) : next)
      }}
    />
  )
}

function ListInput({ label, variable, value, onChange }: VariableInputProps & { variable: Variable }) {
  const query = variable.values_query
  const run = useQueryRun<unknown[]>(useTeamId(), query ? { query: { kind: 'HogQLQuery', query } } : null)
  const rows = run.data?.results
  const options = useMemo(
    () => (query ? choicesOf(rows ?? []) : (variable.values ?? []).map((choice) => ({ value: toText(choice), label: toText(choice) }))),
    [query, rows, variable.values],
  )
  const loading = run.isRunning && !run.data
  const wrap = (input: ReactNode) => <Field label={label} {...(run.error && { error: 'The choices cannot be loaded.' })}>{input}</Field>
  if (variable.is_multi) {
    const values = (Array.isArray(value) ? value : [value]).map(toText).filter((one) => one !== '')
    return wrap(<MultiCombobox aria-label={label} options={options} values={values} loading={loading} placeholder="Pick values" onChange={onChange} />)
  }
  const one = toText(Array.isArray(value) ? value[0] : value)
  if (!query) return wrap(<Select aria-label={label} options={options} value={one} placeholder="Pick a value" onChange={onChange} />)
  return wrap(
    <Combobox
      aria-label={label}
      options={options}
      value={one === '' ? null : one}
      loading={loading}
      placeholder="Pick a value"
      onChange={(next) => onChange(next)}
    />,
  )
}
