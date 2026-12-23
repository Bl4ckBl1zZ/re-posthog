import { MultiCombobox } from '@/components/combobox'
import { Field, Input, TextField } from '@/components/field'
import { useEventChoices } from '@/components/series/api'
import { Checkbox } from '@/components/switch'
import { useState } from 'react'

import { useSettled } from '@/lib/use-settled'

import { AggregationSetting, type EditorProps, NumberBox, Section, Setting } from './parts'
import { type PathsFilter, without } from './query'

const EVENT_TYPES = [
  { value: '$pageview', label: 'Page views' },
  { value: '$screen', label: 'Screens of apps' },
  { value: 'custom_event', label: 'Other events' },
  { value: 'hogql', label: 'An SQL expression' },
]

export function PathSettings(props: EditorProps) {
  const { teamId, query, onChange } = props
  const filter = query.pathsFilter ?? {}
  const change = (next: Partial<PathsFilter>) => onChange({ ...query, pathsFilter: without({ ...filter, ...next }) })
  const types = filter.includeEventTypes ?? []
  const [search, setSearch] = useState('')
  const events = useEventChoices(teamId, useSettled(search.trim()))
  const list = (values: string[]) => (values.length > 0 ? values : undefined)
  return (
    <>
      <Section title="Steps are">
        {EVENT_TYPES.map(({ value, label }) => (
          <Checkbox
            key={value}
            label={label}
            // Without any type, all of them count.
            checked={types.includes(value)}
            onChange={(on) => change({ includeEventTypes: list(on ? [...types, value] : types.filter((type) => type !== value)) })}
          />
        ))}
        {types.includes('hogql') && (
          <Input mono aria-label="SQL expression" placeholder="properties.$pathname" value={filter.pathsHogQLExpression ?? ''} onValueChange={(text) => change({ pathsHogQLExpression: text || undefined })} />
        )}
        {types.length === 0 && <p className="text-xs text-muted">Nothing is chosen, so everything counts.</p>}
      </Section>
      <Section title="Paths">
        <TextField label="Start at" placeholder="/pricing" value={filter.startPoint ?? ''} onValueChange={(text) => change({ startPoint: text || undefined })} />
        <TextField label="End at" placeholder="/signup" value={filter.endPoint ?? ''} onValueChange={(text) => change({ endPoint: text || undefined })} />
        <Field label="Leave out">
          <MultiCombobox
            allowCustom
            aria-label="Leave out"
            placeholder="Events or addresses"
            options={(events.data ?? []).map(({ name }) => ({ value: name, label: name }))}
            loading={events.isFetching}
            onSearch={setSearch}
            values={filter.excludeEvents ?? []}
            onChange={(values) => change({ excludeEvents: list(values) })}
          />
        </Field>
        <Field label="Join addresses" hint="* stands for anything: /product/* is one step for all products.">
          <MultiCombobox allowCustom aria-label="Join addresses" placeholder="/product/*" options={[]} values={filter.pathGroupings ?? []} onChange={(values) => change({ pathGroupings: list(values) })} />
        </Field>
        <Setting label="Steps">
          <NumberBox label="Number of steps" min={2} max={20} value={filter.stepLimit ?? 5} onChange={(stepLimit) => change({ stepLimit })} />
        </Setting>
        <Setting label="Most ways shown">
          <NumberBox label="Most ways shown" min={1} max={1000} value={filter.edgeLimit ?? 50} onChange={(edgeLimit) => change({ edgeLimit })} />
        </Setting>
        <AggregationSetting {...props} />
      </Section>
    </>
  )
}
