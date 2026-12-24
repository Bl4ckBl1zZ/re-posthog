import { useQuery } from '@tanstack/react-query'
import { Plus, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Combobox, MultiCombobox } from '@/components/combobox'
import { Field, Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { Select } from '@/components/select'
import { cx } from '@/lib/cx'
import type { DateRange } from '@/lib/date-range'
import { useSettled } from '@/lib/use-settled'

import { type AttributeFilter, attributeNamesQuery, attributeValuesQuery, type FilterType, type Product } from './api'
import { describe, type Operator, OPERATORS, withFilter, withList, withoutValue } from './filter-list'

/** What logs and spans have besides their attributes. */
const FIELDS: Record<Product, { key: string; label: string; values?: string[] }[]> = {
  logs: [
    { key: 'message', label: 'Message' },
    { key: 'event_name', label: 'Event name' },
    { key: 'trace_id', label: 'Trace ID' },
    { key: 'span_id', label: 'Span ID' },
  ],
  traces: [
    { key: 'name', label: 'Span name' },
    { key: 'status_code', label: 'Status', values: ['OK', 'Error'] },
    { key: 'kind', label: 'Kind', values: ['Internal', 'Server', 'Client', 'Producer', 'Consumer'] },
    { key: 'duration', label: 'Duration (ms)' },
    { key: 'status_message', label: 'Status message' },
    { key: 'trace_id', label: 'Trace ID' },
    { key: 'span_id', label: 'Span ID' },
    { key: 'is_root_span', label: 'Is the first span', values: ['true', 'false'] },
  ],
}

interface Shared {
  product: Product
  dateRange: DateRange
}
interface Props extends Shared {
  filters: AttributeFilter[]
  onChange: (filters: AttributeFilter[]) => void
}

/** A box that names one filter, with a button that removes it. */
export function Chip({ children, name, onRemove }: { children: ReactNode; name: string; onRemove: () => void }) {
  return (
    <span className="inline-flex h-7 max-w-full items-center rounded-md bg-accent-soft pl-0.5 text-accent">
      {children}
      <IconButton size="sm" label={`Remove filter ${name}`} icon={<X size={14} aria-hidden />} onClick={onRemove} />
    </span>
  )
}

/** The filters that are set. A click on one opens it, to change how it compares or its values. */
export function FilterChips({ filters, onChange, ...shared }: Props) {
  return filters.map((filter, index) => (
    <FilterChip
      key={`${index}:${filter.type}:${filter.key}`}
      {...shared}
      filter={filter}
      onChange={(next) => onChange(filters.map((one, at) => (at === index ? next : one)))}
      onRemove={() => onChange(filters.filter((_, at) => at !== index))}
    />
  ))
}

function FilterChip({
  filter,
  onChange,
  onRemove,
  ...shared
}: Shared & { filter: AttributeFilter; onChange: (filter: AttributeFilter) => void; onRemove: () => void }) {
  const [open, setOpen] = useState(false)
  const text = describe(filter)
  return (
    <Chip name={text} onRemove={onRemove}>
      <Popover
        label={`Change filter ${filter.key}`}
        open={open}
        onOpenChange={setOpen}
        trigger={
          <button
            type="button"
            aria-label={`Change filter ${text}`}
            className="min-w-0 truncate rounded-sm px-1.5 font-mono text-xs hover:underline"
          >
            {text}
          </button>
        }
      >
        <FilterEditor
          key={text}
          {...shared}
          start={filter}
          action="Save"
          onDone={(next) => {
            onChange(next)
            setOpen(false)
          }}
        />
      </Popover>
    </Chip>
  )
}

/** A button for one more filter. */
export function AddFilter({ filters, onChange, small = false, ...shared }: Props & { small?: boolean }) {
  const [open, setOpen] = useState(false)
  return (
    <Popover
      label="Filter by attribute"
      open={open}
      onOpenChange={setOpen}
      trigger={
        <Button size={small ? 'sm' : 'md'} icon={<Plus size={14} aria-hidden />}>
          Attribute
        </Button>
      }
    >
      <FilterEditor
        {...shared}
        action="Add filter"
        onDone={(filter) => {
          onChange(withFilter(filters, filter))
          setOpen(false)
        }}
      />
    </Popover>
  )
}

/** Chips and button together, for forms. */
export function AttributeFilters(props: Props) {
  return (
    <div className="flex flex-wrap items-center gap-1.5">
      <FilterChips {...props} />
      <AddFilter {...props} small />
    </div>
  )
}

const split = (picked: string): { type: string; key: string } => {
  const at = picked.indexOf(':')
  return at < 0 ? { type: '', key: '' } : { type: picked.slice(0, at), key: picked.slice(at + 1) }
}
const isOperator = (value: string | undefined): value is Operator => OPERATORS.some((known) => known.value === value)

function FilterEditor({
  product,
  dateRange,
  start,
  action,
  onDone,
}: Shared & { start?: AttributeFilter; action: string; onDone: (filter: AttributeFilter) => void }) {
  const teamId = useTeamId()
  // The type is part of the value: both kinds can have the same name.
  const [picked, setPicked] = useState(start ? `${start.type}:${start.key}` : '')
  const [operator, setOperator] = useState<Operator>(isOperator(start?.operator) ? start.operator : 'exact')
  const [values, setValues] = useState<string[]>(start?.value ?? [])
  const [text, setText] = useState(start?.value?.[0] ?? '')
  const [keySearch, setKeySearch] = useState('')
  const [valueSearch, setValueSearch] = useState('')
  const names = useSettled(keySearch)
  const own = useQuery(attributeNamesQuery(teamId, product, 'log', dateRange, names))
  const resource = useQuery(attributeNamesQuery(teamId, product, 'resource', dateRange, names))
  const { type, key } = split(picked)
  const isField = type === 'log' || type === 'span'
  const kind = type.includes('resource') ? 'resource' : 'log'
  const wanted = useSettled(valueSearch)
  const found = useQuery(attributeValuesQuery(teamId, product, kind, dateRange, isField ? '' : key, wanted))
  const fieldType = product === 'logs' ? 'log' : 'span'
  const options = [
    ...FIELDS[product].map((field) => ({ value: `${fieldType}:${field.key}`, label: field.label, group: product === 'logs' ? 'Log' : 'Span' })),
    ...(own.data?.results ?? []).map(({ name, propertyFilterType }) => ({ value: `${propertyFilterType}:${name}`, label: name, group: 'Attributes' })),
    ...(resource.data?.results ?? []).map(({ name, propertyFilterType }) => ({
      value: `${propertyFilterType}:${name}`,
      label: name,
      group: 'Resource attributes',
    })),
  ]
  const field = isField ? FIELDS[product].find((one) => one.key === key) : undefined
  const known = isField ? (field?.values ?? []) : (found.data?.results ?? []).map(({ name }) => name)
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
        const filter = { key, type: type as FilterType, operator }
        onDone(withoutValue(operator) ? filter : { ...filter, value })
      }}
    >
      <Combobox
        aria-label="Attribute"
        placeholder="Attribute"
        options={options}
        value={picked === '' ? null : picked}
        valueLabel={field?.label ?? key}
        onChange={(next) => {
          setPicked(next)
          setValues([])
          setText('')
          if (next === 'span:duration') setOperator('gt')
          if (next === 'log:message' || next === 'span:status_message') setOperator('icontains')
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
            options={known.map((name) => ({ value: name, label: name }))}
            values={values}
            onChange={setValues}
            onSearch={setValueSearch}
            loading={!isField && found.isFetching}
            allowCustom
          />
        ) : (
          <Field label="Value" hideLabel>
            <Input value={text} onValueChange={setText} placeholder="Value" />
          </Field>
        ))}
      <Button type="submit" variant="primary" disabled={!ready}>
        {action}
      </Button>
    </form>
  )
}

/** The row of what narrows a list, besides the time. */
export function ChipRow({ children, isEmpty }: { children: ReactNode; isEmpty: boolean }) {
  return <div className={cx('flex flex-wrap items-center gap-1.5', isEmpty && 'hidden')}>{children}</div>
}
