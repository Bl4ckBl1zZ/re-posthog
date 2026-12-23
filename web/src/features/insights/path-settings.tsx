import { Button } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Field, Input, TextField } from '@/components/field'
import { useEventChoices } from '@/components/series/api'
import { Select } from '@/components/select'
import { seriesName } from '@/components/series/series'
import { Checkbox, Switch } from '@/components/switch'
import { useState } from 'react'

import { useSettled } from '@/lib/use-settled'

import { AggregationSetting, type EditorProps, NumberBox, Section, Setting } from './parts'
import { type FunnelPathsFilter, optionalSteps, type PathsFilter, without } from './query'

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
        <TextField label="Start at" placeholder="https://example.com/pricing" value={filter.startPoint ?? ''} onValueChange={(text) => change({ startPoint: text || undefined })} />
        <TextField label="End at" placeholder="https://example.com/signup" value={filter.endPoint ?? ''} onValueChange={(text) => change({ endPoint: text || undefined })} />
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
        <Switch
          label="Clean addresses"
          hint="Applies the rules of the project for addresses, such as one name for all orders."
          checked={filter.pathReplacements ?? false}
          onChange={(on) => change({ pathReplacements: on || undefined })}
        />
        {(filter.localPathCleaningFilters ?? []).length > 0 && (
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-muted">Rules of this insight: {filter.localPathCleaningFilters?.map(({ regex, alias }) => `${regex} → ${alias}`).join(', ')}</span>
            <Button size="sm" variant="ghost" onClick={() => change({ localPathCleaningFilters: undefined })}>
              Remove rules
            </Button>
          </div>
        )}
        <Switch
          label="Leave out what follows ? in addresses"
          checked={filter.stripQueryString ?? false}
          onChange={(on) => change({ stripQueryString: on || undefined })}
        />
        <Switch
          label="Show whole addresses"
          hint="Otherwise the chart leaves out what all of them begin with."
          checked={filter.showFullUrls ?? false}
          onChange={(on) => change({ showFullUrls: on || undefined })}
        />
        <Setting label="Steps">
          <NumberBox label="Number of steps" min={2} max={20} value={filter.stepLimit ?? 5} onChange={(stepLimit) => change({ stepLimit })} />
        </Setting>
        <Setting label="Most ways shown">
          <NumberBox label="Most ways shown" min={1} max={1000} value={filter.edgeLimit ?? 50} onChange={(edgeLimit) => change({ edgeLimit })} />
        </Setting>
        <AggregationSetting {...props} />
      </Section>
      <Section title="Around a funnel">
        {query.funnelPathsFilter ? (
          <AroundFunnel filter={query.funnelPathsFilter} onChange={(funnelPathsFilter) => onChange(without({ ...query, funnelPathsFilter }))} />
        ) : (
          <p className="text-xs text-muted">To see only the people of a funnel, open that funnel, click one of its steps and choose the paths there.</p>
        )}
      </Section>
    </>
  )
}

const BETWEEN = 'funnel_path_between_steps'
const PARTS = [
  { value: 'funnel_path_before_step', label: 'Before the step' },
  { value: BETWEEN, label: 'Between the step before and the step' },
  { value: 'funnel_path_after_step', label: 'After the step' },
]

interface AroundFunnelProps {
  filter: FunnelPathsFilter
  onChange: (filter: FunnelPathsFilter | undefined) => void
}

/** Which people of the funnel, and which part of their way. */
function AroundFunnel({ filter, onChange }: AroundFunnelProps) {
  const { funnelSource, funnelPathType, funnelStep } = filter
  const names = (funnelSource.series ?? []).map(seriesName)
  const optional = optionalSteps(funnelSource)
  const steps = names.flatMap((name, index) => {
    const step = index + 1
    // Nothing comes before the first step, and nobody knows when an optional one was.
    const reached = optional.includes(index) || (step === 1 && funnelPathType === BETWEEN) ? [] : [{ value: String(step), label: `Reached ${step}. ${name}` }]
    return index === 0 ? reached : [...reached, { value: String(-step), label: `Lost before ${step}. ${name}` }]
  })
  return (
    <>
      <p className="wrap-anywhere">{names.join(' → ')}</p>
      <Setting label="People who">
        <Select inline aria-label="People of the funnel" options={steps} value={String(funnelStep ?? 1)} onChange={(step) => onChange({ ...filter, funnelStep: Number(step) })} />
      </Setting>
      <Setting label="Their way">
        <Select
          inline
          aria-label="Part of their way"
          options={PARTS}
          value={funnelPathType ?? 'funnel_path_before_step'}
          onChange={(value) => onChange({ ...filter, funnelPathType: value, funnelStep: value === BETWEEN && (funnelStep ?? 1) === 1 ? 2 : (funnelStep ?? 1) })}
        />
      </Setting>
      <div>
        <Button size="sm" variant="ghost" onClick={() => onChange(undefined)}>
          Look at everyone
        </Button>
      </div>
    </>
  )
}
