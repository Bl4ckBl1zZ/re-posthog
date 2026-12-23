import { useQuery } from '@tanstack/react-query'
import { Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { Field, Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import type { DateRange } from '@/lib/date-range'
import { useSettled } from '@/lib/use-settled'

import { type AttributeFilter, attributeNamesQuery, attributeValuesQuery, type Product } from './api'

const OPERATORS = [
  { value: 'exact', label: 'is' },
  { value: 'is_not', label: 'is not' },
  { value: 'icontains', label: 'contains' },
  { value: 'not_icontains', label: 'does not contain' },
  { value: 'regex', label: 'matches regex' },
  { value: 'not_regex', label: 'does not match regex' },
  { value: 'gt', label: 'greater than' },
  { value: 'lt', label: 'less than' },
  { value: 'is_set', label: 'is set' },
  { value: 'is_not_set', label: 'is not set' },
] as const
type Operator = (typeof OPERATORS)[number]['value']

const withoutValue = (operator: string) => operator === 'is_set' || operator === 'is_not_set'
const withList = (operator: string) => operator === 'exact' || operator === 'is_not'

const describe = ({ key, operator, value = [] }: AttributeFilter) => {
  const name = OPERATORS.find((known) => known.value === operator)?.label ?? operator
  return withoutValue(operator) ? `${key} ${name}` : `${key} ${name} ${value.join(', ')}`
}

interface Props {
  product: Product
  dateRange: DateRange
  filters: AttributeFilter[]
  onChange: (filters: AttributeFilter[]) => void
}

/** The attributes that must fit, and a button for another one. */
export function AttributeFilters({ filters, onChange, ...rest }: Props) {
  const [open, setOpen] = useState(false)
  return (
    <>
      {filters.map((filter, index) => (
        <span
          key={`${index}:${describe(filter)}`}
          className="inline-flex h-8 max-w-full items-center gap-1 rounded-md bg-accent-soft pl-2 text-accent"
        >
          <span className="truncate font-mono text-xs">{describe(filter)}</span>
          <IconButton
            label={`Remove filter ${describe(filter)}`}
            icon={<X size={14} aria-hidden />}
            onClick={() => onChange(filters.filter((_, other) => other !== index))}
          />
        </span>
      ))}
      <Popover
        label="Filter by attribute"
        open={open}
        onOpenChange={setOpen}
        trigger={<Button icon={<Plus size={14} aria-hidden />}>Attribute</Button>}
      >
        <NewFilter
          {...rest}
          onAdd={(filter) => {
            onChange([...filters, filter])
            setOpen(false)
          }}
        />
      </Popover>
    </>
  )
}

function NewFilter({ product, dateRange, onAdd }: Omit<Props, 'filters' | 'onChange'> & { onAdd: (filter: AttributeFilter) => void }) {
  const teamId = useTeamId()
  const [picked, setPicked] = useState('')
  const [operator, setOperator] = useState<Operator>('exact')
  const [values, setValues] = useState<string[]>([])
  const [text, setText] = useState('')
  const [keySearch, setKeySearch] = useState('')
  const [valueSearch, setValueSearch] = useState('')
  const names = useSettled(keySearch)
  const own = useQuery(attributeNamesQuery(teamId, product, 'log', dateRange, names))
  const resource = useQuery(attributeNamesQuery(teamId, product, 'resource', dateRange, names))
  // The type is part of the value: both kinds can have the same name.
  const [type = '', key = ''] = picked === '' ? [] : [picked.slice(0, picked.indexOf(':')), picked.slice(picked.indexOf(':') + 1)]
  const kind = type.includes('resource') ? 'resource' : 'log'
  const found = useQuery(attributeValuesQuery(teamId, product, kind, dateRange, key, useSettled(valueSearch)))
  const options = [
    ...(own.data?.results ?? []).map((result) => ({ ...result, group: product === 'logs' ? 'Log' : 'Span' })),
    ...(resource.data?.results ?? []).map((result) => ({ ...result, group: 'Resource' })),
  ].map(({ name, propertyFilterType, group }) => ({ value: `${propertyFilterType}:${name}`, label: name, group }))
  const isList = withList(operator)
  const value = isList ? values : text.trim() === '' ? [] : [text.trim()]
  const ready = key !== '' && (withoutValue(operator) || value.length > 0)
  return (
    <form
      className="flex w-72 flex-col gap-3 p-3"
      onSubmit={(event) => {
        event.preventDefault()
        // Forms around it in the React tree must not get this.
        event.stopPropagation()
        if (!ready) return
        const filter = { key, type: type as AttributeFilter['type'], operator }
        onAdd(withoutValue(operator) ? filter : { ...filter, value })
      }}
    >
      <Combobox
        aria-label="Attribute"
        placeholder="Attribute"
        options={options}
        value={picked === '' ? null : picked}
        valueLabel={key}
        onChange={(next) => {
          setPicked(next)
          setValues([])
        }}
        onSearch={setKeySearch}
        loading={own.isFetching || resource.isFetching}
        empty="No attribute in this time has this name."
      />
      <Select aria-label="Comparison" options={OPERATORS} value={operator} onChange={setOperator} />
      {!withoutValue(operator) &&
        (isList ? (
          <MultiCombobox
            aria-label="Values"
            placeholder="Values"
            options={(found.data?.results ?? []).map(({ name }) => ({ value: name, label: name }))}
            values={values}
            onChange={setValues}
            onSearch={setValueSearch}
            loading={found.isFetching}
            allowCustom
          />
        ) : (
          <Field label="Value" hideLabel>
            <Input value={text} onValueChange={setText} placeholder="Value" />
          </Field>
        ))}
      <Button type="submit" variant="primary" disabled={!ready}>
        Add filter
      </Button>
    </form>
  )
}
