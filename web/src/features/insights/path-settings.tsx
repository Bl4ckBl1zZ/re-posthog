import { X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { MultiCombobox } from '@/components/combobox'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { useEventChoices } from '@/components/series/api'
import { Select } from '@/components/select'
import { seriesName } from '@/components/series/series'
import { Checkbox, Switch } from '@/components/switch'
import { type TaxonomicGroup, TaxonomicPicker } from '@/components/taxonomic-picker'
import { eventLabel } from '@/lib/labels'
import { useSettled } from '@/lib/use-settled'

import { AggregationSetting, type EditorProps, Labelled, NumberBox, Section, Setting } from './parts'
import { type FunnelPathsFilter, optionalSteps, type PathsFilter, without } from './query'

const EVENT_TYPES = [
  { value: '$pageview', label: 'Page views', group: 'page_urls' },
  { value: '$screen', label: 'Screen views', group: 'screens' },
  { value: 'custom_event', label: 'Custom events', group: 'events' },
  { value: 'hogql', label: 'SQL expression', group: null },
] as const

const usePaths = ({ query, onChange }: EditorProps) => {
  const filter = query.pathsFilter ?? {}
  return {
    filter,
    types: filter.includeEventTypes ?? [],
    change: (next: Partial<PathsFilter>) => onChange({ ...query, pathsFilter: without({ ...filter, ...next }) }),
  }
}

const list = (values: string[]) => (values.length > 0 ? values : undefined)

/** What can be a step, from the kinds that count. */
function groupsOf(types: readonly string[]): TaxonomicGroup[] {
  const groups = EVENT_TYPES.flatMap(({ value, group }) => (group !== null && (types.length === 0 || types.includes(value)) ? [group] : []))
  return groups.length > 0 ? groups : ['page_urls', 'events']
}

/** What counts as a step, and where the ways start and end. */
export function PathSteps(props: EditorProps) {
  const { filter, types, change } = usePaths(props)
  const groups = filter.pathGroupings ?? []
  const around = props.query.funnelPathsFilter
  return (
    <Section title="General">
      <Labelled label="Event types">
        <div className="flex flex-wrap gap-x-4 gap-y-2">
          {EVENT_TYPES.map(({ value, label }) => (
            <Checkbox
              key={value}
              label={label}
              // Without any type, all of them count.
              checked={types.includes(value)}
              onChange={(on) => change({ includeEventTypes: list(on ? [...types, value] : types.filter((type) => type !== value)) })}
            />
          ))}
        </div>
        {types.length === 0 && <p className="text-xs text-muted">Nothing is chosen, so everything counts.</p>}
      </Labelled>
      {types.includes('hogql') && (
        <Labelled label="SQL expression">
          <Input mono aria-label="SQL expression" placeholder="properties.$pathname" value={filter.pathsHogQLExpression ?? ''} onValueChange={(text) => change({ pathsHogQLExpression: text || undefined })} />
        </Labelled>
      )}
      <Labelled label="Wildcard groups" hint="* stands for anything: /merchant/*/payment is one step for all merchants.">
        <MultiCombobox allowCustom aria-label="Wildcard groups" placeholder="/merchant/*/payment" options={[]} values={groups} onChange={(values) => change({ pathGroupings: list(values) })} />
      </Labelled>
      <Labelled label="Starts at">
        <PathPoint name="start" groups={groupsOf(types)} wildcards={groups} value={filter.startPoint} onChange={(startPoint) => change({ startPoint })} />
      </Labelled>
      <Labelled label="Ends at">
        <PathPoint name="end" groups={groupsOf(types)} wildcards={groups} value={filter.endPoint} onChange={(endPoint) => change({ endPoint })} />
      </Labelled>
      {around && (
        <Labelled label="Around a funnel">
          <AroundFunnel filter={around} onChange={(funnelPathsFilter) => props.onChange(without({ ...props.query, funnelPathsFilter }))} />
        </Labelled>
      )}
    </Section>
  )
}

interface PathPointProps {
  name: 'start' | 'end'
  groups: TaxonomicGroup[]
  wildcards: string[]
  value: string | undefined
  onChange: (value: string | undefined) => void
}

/** One place of the ways, chosen from real addresses, screens and events, or from one's own wildcards. */
function PathPoint({ name, groups, wildcards, value, onChange }: PathPointProps) {
  return (
    <div className="flex min-w-0 items-center gap-1">
      <TaxonomicPicker
        groups={groups}
        placeholder="Find an address or event"
        {...(value !== undefined && { value: { group: groups[0]!, name: value, value } })}
        onPick={(item) => onChange(String(item.value))}
        trigger={
          <Button size="sm">
            <span className="sr-only">{`Paths ${name} at: ${value ?? 'anything'}`}</span>
            <span aria-hidden className="max-w-64 truncate">{value === undefined ? `Add ${name} point` : value.startsWith('$') ? eventLabel(value) : value}</span>
          </Button>
        }
      />
      {wildcards.length > 0 && (
        <Menu trigger={<Button size="sm" variant="ghost">Wildcards</Button>}>
          {wildcards.map((one) => (
            <MenuItem key={one} onSelect={() => onChange(one)}>
              <span className="font-mono text-xs">{one}</span>
            </MenuItem>
          ))}
        </Menu>
      )}
      {value !== undefined && <IconButton size="sm" label={`Remove ${name} point`} icon={<X size={12} aria-hidden />} onClick={() => onChange(undefined)} />}
    </div>
  )
}

export function PathSettings(props: EditorProps) {
  const { filter, change } = usePaths(props)
  return (
    <Section title="Path settings" closed summary={`${filter.edgeLimit ?? 50} paths at most`}>
      <AggregationSetting {...props} />
      <Setting label="Maximum number of paths">
        <NumberBox label="Maximum number of paths" min={1} max={1000} value={filter.edgeLimit ?? 50} onChange={(edgeLimit) => change({ edgeLimit })} />
      </Setting>
      <Setting label="Number of people on each path">
        <span className="text-muted">Between</span>
        <NumberBox label="Fewest people on a path" optional min={0} max={100_000} placeholder="0" value={filter.minEdgeWeight} onChange={(minEdgeWeight) => change({ minEdgeWeight })} />
        <span className="text-muted">and</span>
        <NumberBox label="Most people on a path" optional min={0} max={100_000} placeholder="Any" value={filter.maxEdgeWeight} onChange={(maxEdgeWeight) => change({ maxEdgeWeight })} />
        <span className="text-muted">persons</span>
      </Setting>
      <Switch
        label="Path cleaning rules"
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
      <Switch label="Leave out what follows ? in addresses" checked={filter.stripQueryString ?? false} onChange={(on) => change({ stripQueryString: on || undefined })} />
      <Switch label="Show full URLs" hint="Otherwise the chart leaves out what all of them begin with." checked={filter.showFullUrls ?? false} onChange={(on) => change({ showFullUrls: on || undefined })} />
    </Section>
  )
}

export function PathExclusions(props: EditorProps) {
  const { teamId } = props
  const { filter, change } = usePaths(props)
  const [search, setSearch] = useState('')
  const events = useEventChoices(teamId, useSettled(search.trim()))
  const values = filter.excludeEvents ?? []
  return (
    <Section title="Exclusions" closed summary={values.length > 0 ? values.map(eventLabel).join(', ') : undefined}>
      <MultiCombobox
        allowCustom
        aria-label="Exclusions"
        placeholder="Events or addresses, also with *"
        options={(events.data ?? []).map(({ name }) => ({ value: name, label: eventLabel(name) }))}
        loading={events.isFetching}
        onSearch={setSearch}
        values={values}
        onChange={(next) => change({ excludeEvents: list(next) })}
      />
    </Section>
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
