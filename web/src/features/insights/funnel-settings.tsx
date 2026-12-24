import { Plus, X } from 'lucide-react'
import { useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Checkbox } from '@/components/switch'
import { Input } from '@/components/field'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { isEditableSeries, seriesName } from '@/components/series/series'
import { SeriesEditor } from '@/components/series/series-editor'
import { eventLabel } from '@/lib/labels'

import { AggregationSetting, type EditorProps, Labelled, NumberBox, Section, Setting } from './parts'
import { canBeOptional, type Exclusion, type FunnelsFilter, isOptional, without, withOptional } from './query'
import { SeriesOffers } from './save-as-action'

const VIEWS = [
  { value: 'steps', label: 'Conversion steps', description: 'How many people get from step to step.' },
  { value: 'time_to_convert', label: 'Time to convert', description: 'How long people need between two steps.' },
  { value: 'trends', label: 'Historical trends', description: 'How the conversion changes over time.' },
]
const ORDERS = [
  { value: 'ordered', label: 'In this order', description: 'Other events may happen in between.' },
  { value: 'strict', label: 'Directly after each other', description: 'Nothing else may happen in between.' },
  { value: 'unordered', label: 'In any order' },
]
const UNITS = ['second', 'minute', 'hour', 'day', 'week', 'month'].map((value) => ({ value, label: `${value}s` }))
const REFERENCES = [
  { value: 'total', label: 'Share of the first step' },
  { value: 'previous', label: 'Share of the step before' },
]
const BY_SIZE = 'size'
const SORTINGS = [
  { value: BY_SIZE, label: 'Largest first' },
  { value: 'breakdown_value', label: 'By name' },
  { value: '-total_conversion', label: 'Highest conversion first' },
  { value: 'total_conversion', label: 'Lowest conversion first' },
]
const ATTRIBUTIONS = [
  { value: 'first_touch', label: 'First step' },
  { value: 'last_touch', label: 'Last step' },
  { value: 'all_events', label: 'All steps' },
  { value: 'step', label: 'One step' },
]

const useFunnel = ({ query, onChange }: EditorProps) => {
  const series = query.series ?? []
  const filter = query.funnelsFilter ?? {}
  return {
    series,
    filter,
    change: (next: Partial<FunnelsFilter>) => onChange({ ...query, funnelsFilter: without({ ...filter, ...next }) }),
    view: filter.funnelVizType ?? 'steps',
    steps: series.map((node, index) => ({ value: String(index), label: `${index + 1}. ${eventLabel(seriesName(node))}` })),
  }
}

/** The steps, with the kind of funnel beside their title. */
export function FunnelSteps(props: EditorProps) {
  const { teamId, query, onChange } = props
  const { series, filter, change, view, steps } = useFunnel(props)
  /** Exclusions and ranges name steps by their number, which may be gone. */
  const setSeries = (next: typeof series) => {
    const last = next.length - 1
    const { exclusions, funnelFromStep, funnelToStep } = filter
    const kept = exclusions?.filter((item) => item.funnelFromStep < item.funnelToStep && item.funnelToStep <= last)
    const fits = (step: number | undefined) => (step !== undefined && step > last ? undefined : step)
    onChange({
      ...query,
      // Someone has to begin somewhere.
      series: next.map((node, index) => (index === 0 && isOptional(node) ? withOptional(node, false) : node)),
      funnelsFilter: without({
        ...filter,
        exclusions: kept?.length ? kept : undefined,
        funnelFromStep: fits(funnelFromStep),
        funnelToStep: fits(funnelToStep),
      }),
    })
  }
  return (
    <Section title="Steps" summary={steps.map(({ label }) => label).join(', ')} extra={<Select inline aria-label="View of the funnel" options={VIEWS} value={view} onChange={(funnelVizType) => change({ funnelVizType })} />}>
      <SeriesEditor
        teamId={teamId}
        series={series}
        onChange={setSeries}
        math="funnel"
        numbered
        canCombine
        addLabel="Add step"
        extra={(node, index, change) =>
          // One that is set can always be taken away, as the server refuses it elsewhere.
          index > 0 && (canBeOptional(filter) || isOptional(node)) ? (
            <Checkbox label="Optional" hint="Counts too who goes on without this step." checked={isOptional(node)} onChange={(on) => change(withOptional(node, on))} />
          ) : null
        }
      />
      <SeriesOffers teamId={teamId} series={series} onChange={setSeries} />
      {view !== 'steps' && steps.length > 1 && (
        <Setting label={view === 'trends' ? 'Conversion rate between' : 'Time between'}>
          <Select inline aria-label="From step" options={steps.slice(0, -1)} value={String(filter.funnelFromStep ?? 0)} onChange={(value) => change({ funnelFromStep: Number(value) })} />
          <Select inline aria-label="To step" options={steps.slice(1)} value={String(filter.funnelToStep ?? steps.length - 1)} onChange={(value) => change({ funnelToStep: Number(value) })} />
        </Setting>
      )}
    </Section>
  )
}

export function FunnelSettings(props: EditorProps) {
  const { teamId } = props
  const { filter, change, view, steps } = useFunnel(props)
  const time = `${filter.funnelWindowInterval ?? 14} ${filter.funnelWindowIntervalUnit ?? 'day'}s`
  return (
    <Section title="Funnel settings" closed summary={[time, filter.funnelOrderType && filter.funnelOrderType !== 'ordered' && ORDERS.find(({ value }) => value === filter.funnelOrderType)?.label].filter(Boolean).join(', ')}>
      <Counted {...props} />
      <Setting label="Conversion window">
        <NumberBox label="Time to finish" min={1} max={1000} value={filter.funnelWindowInterval ?? 14} onChange={(funnelWindowInterval) => change({ funnelWindowInterval })} />
        <Select inline aria-label="Unit of the time to finish" options={UNITS} value={filter.funnelWindowIntervalUnit ?? 'day'} onChange={(funnelWindowIntervalUnit) => change({ funnelWindowIntervalUnit })} />
      </Setting>
      <Setting label="Step order">
        <Select inline aria-label="Order of the steps" options={ORDERS} value={filter.funnelOrderType ?? 'ordered'} onChange={(funnelOrderType) => change({ funnelOrderType })} />
      </Setting>
      {view === 'steps' && (
        <Setting label="Conversion rate">
          <Select inline aria-label="What percentages mean" options={REFERENCES} value={filter.funnelStepReference ?? 'total'} onChange={(funnelStepReference) => change({ funnelStepReference })} />
        </Setting>
      )}
      {steps.length > 1 && (
        <Labelled label="Exclusion steps">
          <Exclusions teamId={teamId} steps={steps} exclusions={filter.exclusions ?? []} onChange={(exclusions) => change({ exclusions: exclusions.length > 0 ? exclusions : undefined })} />
        </Labelled>
      )}
    </Section>
  )
}

/** From which step the value of the breakdown is taken, and the order of the values. */
export function Attribution(props: EditorProps) {
  const { filter, change, view, steps } = useFunnel(props)
  if (Object.keys(props.query.breakdownFilter ?? {}).length === 0) return null
  return (
    <>
      <Setting label="Breakdown attribution">
        <Select
          inline
          aria-label="Which step decides the breakdown"
          options={ATTRIBUTIONS}
          value={filter.breakdownAttributionType ?? 'first_touch'}
          onChange={(value) => change({ breakdownAttributionType: value, breakdownAttributionValue: value === 'step' ? 0 : undefined })}
        />
        {filter.breakdownAttributionType === 'step' && (
          <Select inline aria-label="Step of the breakdown" options={steps} value={String(filter.breakdownAttributionValue ?? 0)} onChange={(value) => change({ breakdownAttributionValue: Number(value) })} />
        )}
      </Setting>
      {view === 'steps' && (
        <Setting label="Order of values">
          <Select
            inline
            aria-label="Order of the breakdown values"
            // The table below the funnel has more, such as the time of a step.
            options={filter.breakdownSorting && !SORTINGS.some(({ value }) => value === filter.breakdownSorting) ? [...SORTINGS, { value: filter.breakdownSorting, label: 'By a column of the table' }] : SORTINGS}
            value={filter.breakdownSorting || BY_SIZE}
            onChange={(value) => change({ breakdownSorting: value === BY_SIZE ? undefined : value })}
          />
        </Setting>
      )}
    </>
  )
}

/** What PostHog writes for persons and for sessions. */
const PERSON = 'person_id'
const SESSION = 'properties.$session_id'
const OTHERS = [
  { value: 'session', label: 'Sessions' },
  { value: 'sql', label: 'An SQL expression' },
]

/** Who goes through the funnel. */
function Counted(props: EditorProps) {
  const { query, onChange } = props
  const [writing, setWriting] = useState(false)
  const by = query.funnelsFilter?.funnelAggregateByHogQL?.trim() ? query.funnelsFilter.funnelAggregateByHogQL : PERSON
  // A kind of group wins over the expression, as on the server.
  const other =
    typeof query.aggregation_group_type_index === 'number' ? undefined : writing ? 'sql' : by === PERSON ? undefined : by === SESSION ? 'session' : 'sql'
  const count = (expression: string | undefined) => {
    const { aggregation_group_type_index: _group, ...rest } = query
    onChange({ ...rest, funnelsFilter: without({ ...query.funnelsFilter, funnelAggregateByHogQL: expression }) })
  }
  return (
    <>
      <AggregationSetting
        {...props}
        others={OTHERS}
        other={other}
        onOther={(value) => {
          setWriting(value === 'sql')
          count(value === 'session' ? SESSION : value === 'sql' ? 'distinct_id' : undefined)
        }}
      />
      {other === 'sql' && (
        <>
          <Input
            mono
            aria-label="Expression that is counted"
            placeholder="properties.order_id"
            value={by === PERSON ? '' : by}
            onValueChange={(text) => {
              setWriting(true)
              count(text.trim() === '' ? undefined : text)
            }}
          />
          <p className="text-xs text-muted">Each value goes through the funnel once. Without an expression, persons are counted.</p>
        </>
      )}
    </>
  )
}

interface ExclusionsProps {
  teamId: number
  steps: { value: string; label: string }[]
  exclusions: Exclusion[]
  onChange: (exclusions: Exclusion[]) => void
}

/** Events that must not happen between two steps. */
function Exclusions({ teamId, steps, exclusions, onChange }: ExclusionsProps) {
  return (
    <>
      {exclusions.map((item, index) => {
        const change = (next: Partial<Exclusion>) => onChange(exclusions.with(index, { ...item, ...next } as Exclusion))
        const value = !isEditableSeries(item)
          ? null
          : item.kind === 'ActionsNode'
            ? ({ type: 'action', id: item.id, name: item.name ?? `Action ${item.id}` } as const)
            : ({ type: 'event', event: item.event } as const)
        return (
          <div key={index} role="group" aria-label={`Exclusion ${index + 1}`} className="flex flex-col gap-2 rounded-md border border-line p-2">
            <div className="flex items-center gap-2">
              <span className="shrink-0 text-muted">Without</span>
              <div className="min-w-0 flex-1">
                <EventPicker
                  teamId={teamId}
                  value={value}
                  aria-label={`Event of exclusion ${index + 1}`}
                  onChange={(entity) => {
                    const { funnelFromStep, funnelToStep } = item
                    const node =
                      entity.type === 'action'
                        ? { kind: 'ActionsNode' as const, id: entity.id, name: entity.name }
                        : { kind: 'EventsNode' as const, event: entity.event }
                    onChange(exclusions.with(index, { ...node, funnelFromStep, funnelToStep }))
                  }}
                />
              </div>
              <IconButton label={`Remove exclusion ${index + 1}`} icon={<X size={14} aria-hidden />} onClick={() => onChange(exclusions.toSpliced(index, 1))} />
            </div>
            {steps.length > 2 && (
              <div className="flex flex-wrap items-center gap-2 text-muted">
                between
                <Select inline aria-label="Excluded after step" options={steps.slice(0, -1)} value={String(item.funnelFromStep)} onChange={(from) => change({ funnelFromStep: Number(from), funnelToStep: Math.max(item.funnelToStep, Number(from) + 1) })} />
                and
                <Select inline aria-label="Excluded before step" options={steps.slice(item.funnelFromStep + 1)} value={String(item.funnelToStep)} onChange={(to) => change({ funnelToStep: Number(to) })} />
              </div>
            )}
          </div>
        )
      })}
      <div>
        <Button
          size="sm"
          variant="ghost"
          icon={<Plus size={14} aria-hidden />}
          onClick={() => onChange([...exclusions, { kind: 'EventsNode', event: '$pageleave', funnelFromStep: 0, funnelToStep: steps.length - 1 }])}
        >
          Add exclusion
        </Button>
      </div>
    </>
  )
}
