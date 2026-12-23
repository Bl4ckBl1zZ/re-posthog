import { queryOptions, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { type Page, projectPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import type { FilterValue, PropertyFilter } from '@/components/property-filter/filter'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { usePropertyValues } from '@/components/property-filter/api'
import { OPERATORS, type PropertyOperator } from '@/components/property-filter/operators'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { useSettled } from '@/lib/use-settled'

/** A choice of a quick filter, in PostHog's format. */
export interface QuickFilterOption {
  id: string
  label: string
  operator: string
  value: string | string[] | null
}

export interface QuickFilter {
  id: string
  name: string
  property_name: string
  /** `auto-discovery` offers the values that events have. */
  type: 'manual-options' | 'auto-discovery'
  options: QuickFilterOption[]
  contexts: string[]
}

const path = (teamId: number, rest = '') => projectPath(teamId, `quick_filters/${rest}`)
const filtersQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['quick-filters', teamId],
    queryFn: ({ signal }) => request<Page<QuickFilter>>('GET', path(teamId), { query: { context: 'dashboards' }, signal }).then(({ results }) => results),
    refetchOnWindowFocus: false,
  })

/** The choice of each filter, as in the address: `filter:choice,filter:choice`, like in PostHog. */
export type QuickChoices = Record<string, string>

export function readChoices(text: string | undefined): QuickChoices {
  const pairs = (text ?? '').split(',').flatMap((entry): [string, string][] => {
    const at = entry.indexOf(':')
    try {
      const choice = decodeURIComponent(entry.slice(at + 1))
      return at > 0 && choice !== '' ? [[entry.slice(0, at), choice]] : []
    } catch {
      return []
    }
  })
  return Object.fromEntries(pairs)
}

export function writeChoices(choices: QuickChoices): string | undefined {
  const entries = Object.entries(choices).map(([id, choice]) => `${id}:${encodeURIComponent(choice)}`)
  return entries.length > 0 ? entries.join(',') : undefined
}

/** Found values have this in front of them, so that they are no ids of other choices. */
const FOUND = '~'

function optionOf({ type, options }: QuickFilter, choice: string): QuickFilterOption | undefined {
  if (type !== 'auto-discovery') return options.find(({ id }) => id === choice)
  const value = choice.startsWith(FOUND) ? choice.slice(FOUND.length) : ''
  return value === '' ? undefined : { id: choice, label: value, operator: 'exact', value }
}

/** The filters that the choices stand for. They are for whoever looks, and are never saved. */
export function quickProperties(filters: readonly QuickFilter[], choices: QuickChoices): PropertyFilter[] {
  return filters.flatMap((filter) => {
    const option = choices[filter.id] === undefined ? undefined : optionOf(filter, choices[filter.id]!)
    if (!option) return []
    const value: FilterValue | undefined = option.value ?? undefined
    return [{ type: 'event', key: filter.property_name, operator: option.operator as PropertyOperator, ...(value !== undefined && { value }) }]
  })
}

/** Those of a dashboard, in its order. `undefined` while they load. */
export function useQuickFilters(ids: readonly string[] | undefined): QuickFilter[] | undefined {
  const teamId = useTeamId()
  const has = ids !== undefined && ids.length > 0
  const all = useQuery({ ...filtersQuery(teamId), enabled: has })
  if (!has) return []
  // Without them the dashboard still works.
  if (all.error) return []
  return all.data && ids.flatMap((id) => all.data.find((filter) => filter.id === id) ?? [])
}

interface BarProps {
  filters: readonly QuickFilter[]
  choices: QuickChoices
  onChange: (choices: QuickChoices) => void
}

export function QuickFilterBar({ filters, choices, onChange }: BarProps) {
  const pick = (id: string, choice: string) => {
    const { [id]: _, ...others } = choices
    onChange(choice === ANY ? others : { ...others, [id]: choice })
  }
  return filters.map((filter) =>
    filter.type === 'auto-discovery' ? (
      <FoundValues key={filter.id} filter={filter} choice={choices[filter.id]} onPick={(choice) => pick(filter.id, choice)} />
    ) : (
      <Select
        key={filter.id}
        inline
        aria-label={filter.name}
        value={choices[filter.id] !== undefined && optionOf(filter, choices[filter.id]!) ? choices[filter.id]! : ANY}
        options={[{ value: ANY, label: anyOf(filter) }, ...filter.options.map(({ id, label }) => ({ value: id, label }))]}
        onChange={(choice) => pick(filter.id, choice)}
      />
    ),
  )
}

const ANY = ''
const anyOf = ({ name }: QuickFilter) => `Any ${name}`

function FoundValues({ filter, choice, onPick }: { filter: QuickFilter; choice: string | undefined; onPick: (choice: string) => void }) {
  const teamId = useTeamId()
  const [search, setSearch] = useState('')
  const values = usePropertyValues(teamId, { type: 'event', key: filter.property_name, groupTypeIndex: null }, useSettled(search.trim()), true)
  const chosen = choice === undefined ? undefined : optionOf(filter, choice)
  return (
    <Combobox
      inline
      aria-label={filter.name}
      value={chosen ? chosen.id : ANY}
      {...(chosen && { valueLabel: chosen.label })}
      options={[{ value: ANY, label: anyOf(filter) }, ...(values.data ?? []).filter((value) => value !== '').map((value) => ({ value: FOUND + value, label: value }))]}
      loading={values.isPending}
      onSearch={setSearch}
      onChange={onPick}
    />
  )
}

// --- Which ones a dashboard has, and what they offer --------------------------------------------

interface DialogProps {
  open: boolean
  onClose: () => void
  /** Those of the dashboard. */
  ids: readonly string[]
  pending: boolean
  error: Error | null
  onSave: (ids: string[]) => void
}

export function QuickFiltersDialog({ open, onClose, ids, pending, error, onSave }: DialogProps) {
  const teamId = useTeamId()
  const all = useQuery({ ...filtersQuery(teamId), enabled: open })
  const [chosen, setChosen] = useState<readonly string[]>(ids)
  const [editing, setEditing] = useState<QuickFilter | 'new' | null>(null)
  if (editing !== null) {
    return (
      <FilterDialog
        filter={editing === 'new' ? null : editing}
        onClose={() => setEditing(null)}
        onSaved={({ id }) => {
          if (editing === 'new') setChosen([...chosen, id])
          setEditing(null)
        }}
        onDeleted={(id) => {
          setChosen(chosen.filter((other) => other !== id))
          setEditing(null)
        }}
      />
    )
  }
  return (
    <Dialog
      open={open}
      onOpenChange={(next) => !next && onClose()}
      title="Quick filters"
      description="Lists of choices on top of the dashboard. What somebody picks is only for them, and is in the address."
    >
      <div className="flex flex-col gap-3">
        {all.error ? (
          <ErrorState error={all.error} onRetry={() => void all.refetch()} />
        ) : !all.data ? (
          <LoadingState />
        ) : all.data.length === 0 ? (
          <EmptyState title="No quick filters yet">Make one for a property that people often filter by, such as a plan or a country.</EmptyState>
        ) : (
          <ul className="flex flex-col rounded-md border border-line">
            {all.data.map((filter) => (
              <li key={filter.id} className="flex items-center gap-2 border-b border-line px-3 py-2 last:border-0">
                <div className="min-w-0 flex-1">
                  <Checkbox
                    label={filter.name}
                    hint={filter.property_name}
                    checked={chosen.includes(filter.id)}
                    onChange={(on) => setChosen(on ? [...chosen, filter.id] : chosen.filter((id) => id !== filter.id))}
                  />
                </div>
                <IconButton size="sm" label={`Edit ${filter.name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(filter)} />
              </li>
            ))}
          </ul>
        )}
        <div>
          <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => setEditing('new')}>
            New quick filter
          </Button>
        </div>
        {error && <p role="alert" className="text-danger">{error.message}</p>}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={pending} onClick={() => onSave([...chosen])}>
            Save
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}

const WITH_TEXT = Object.entries(OPERATORS).filter(([, { input }]) => ['many', 'text', 'none'].includes(input))
const newOption = (): QuickFilterOption => ({ id: crypto.randomUUID(), label: '', operator: 'exact', value: '' })
const textOf = ({ value }: QuickFilterOption) => (Array.isArray(value) ? value.join(', ') : (value ?? ''))

interface FilterDialogProps {
  /** `null` for a new one. */
  filter: QuickFilter | null
  onClose: () => void
  onSaved: (filter: QuickFilter) => void
  onDeleted: (id: string) => void
}

function FilterDialog({ filter, onClose, onSaved, onDeleted }: FilterDialogProps) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const [property, setProperty] = useState(filter?.property_name ?? '')
  const [type, setType] = useState(filter?.type ?? 'manual-options')
  const [options, setOptions] = useState(filter?.options.length ? filter.options : [newOption()])
  const refresh = () => client.invalidateQueries({ queryKey: filtersQuery(teamId).queryKey })
  const save = useMutation({
    mutationFn: (name: string) => {
      const inputOf = (operator: string) => (Object.hasOwn(OPERATORS, operator) ? OPERATORS[operator as PropertyOperator].input : 'text')
      // Empty rows are none, and the name of a choice can be its value.
      const complete = options
        .map((option) => ({ ...option, label: option.label.trim() || textOf(option), value: inputOf(option.operator) === 'none' ? null : option.value }))
        .filter(({ label }) => label !== '')
      const body = { name, property_name: property, type, options: complete, contexts: filter?.contexts ?? ['dashboards'] }
      return filter ? request<QuickFilter>('PATCH', path(teamId, `${filter.id}/`), { body }) : request<QuickFilter>('POST', path(teamId), { body })
    },
    onSuccess: async (saved) => {
      await refresh()
      onSaved(saved)
    },
  })
  const remove = useMutation({
    mutationFn: (id: string) => request<undefined>('DELETE', path(teamId, `${id}/`)),
    onSuccess: async (_, id) => {
      await refresh()
      onDeleted(id)
    },
  })
  const change = (index: number, next: Partial<QuickFilterOption>) => setOptions(options.with(index, { ...options[index]!, ...next }))
  return (
    <Dialog open size="lg" onOpenChange={(next) => !next && onClose()} title={filter ? `Quick filter ${filter.name}` : 'New quick filter'}>
      <Form<{ name: string }> error={save.error ?? remove.error} onSubmit={({ name }) => save.mutate(name)}>
        <TextField label="Name" name="name" required maxLength={200} defaultValue={filter?.name ?? ''} placeholder="Plan" />
        <Field label="Property of the event">
          <KeyPicker
            teamId={teamId}
            types={['event']}
            placeholder="Choose a property"
            filter={property === '' ? null : { type: 'event', key: property, operator: 'exact' }}
            onPick={({ key }) => setProperty(key)}
          />
        </Field>
        <Field label="Choices">
          <Select
            value={type}
            onChange={setType}
            options={[
              { value: 'manual-options', label: 'Those below' },
              { value: 'auto-discovery', label: 'All values that events have' },
            ]}
          />
        </Field>
        {type === 'manual-options' && (
          <div role="group" aria-label="Choices" className="flex flex-col gap-2">
            {options.map((option, index) => {
              const hasValue = !Object.hasOwn(OPERATORS, option.operator) || OPERATORS[option.operator as PropertyOperator].input !== 'none'
              return (
                <div key={option.id} className="flex flex-wrap items-center gap-2">
                  <Input aria-label={`Name of choice ${index + 1}`} placeholder="Name" value={option.label} onValueChange={(label) => change(index, { label })} />
                  <Select
                    inline
                    aria-label={`Condition of choice ${index + 1}`}
                    value={option.operator}
                    options={[
                      ...WITH_TEXT.map(([value, { label }]) => ({ value, label })),
                      ...(WITH_TEXT.some(([value]) => value === option.operator) ? [] : [{ value: option.operator, label: option.operator }]),
                    ]}
                    onChange={(operator) => change(index, { operator })}
                  />
                  {hasValue && (
                    <Input
                      aria-label={`Value of choice ${index + 1}`}
                      placeholder={Array.isArray(option.value) ? 'Values, with commas between them' : 'Value'}
                      value={textOf(option)}
                      onValueChange={(text) => change(index, { value: Array.isArray(option.value) ? text.split(',').map((part) => part.trimStart()) : text })}
                    />
                  )}
                  <IconButton
                    size="sm"
                    label={`Remove choice ${index + 1}`}
                    icon={<X size={14} aria-hidden />}
                    disabled={options.length === 1}
                    onClick={() => setOptions(options.toSpliced(index, 1))}
                  />
                </div>
              )
            })}
            <div>
              <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => setOptions([...options, newOption()])}>
                Add choice
              </Button>
            </div>
          </div>
        )}
        <DialogActions>
          {filter && (
            <Button variant="danger" loading={remove.isPending} onClick={() => remove.mutate(filter.id)}>
              Delete for all dashboards
            </Button>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={save.isPending} disabled={property === ''}>
            Save filter
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
