import { X } from 'lucide-react'
import { type ReactNode, useId, useState } from 'react'

import { type QuerySpec, useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PropertyFilterEditor } from '@/components/property-filter'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { SeriesEditor } from '@/components/series/series-editor'
import { isEditableSeries, isSeriesComplete, seriesName } from '@/components/series/series'
import { Checkbox } from '@/components/switch'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import type { AnyMetric, Breakdown, Limits, Metric, Node, TimeUnit, ValueFormat } from './api'
import { afterEdit, canHaveThreshold, isOld, METRIC_TYPES, metricProblem, newMetric, nodesOf, remake, withType } from './metric'
import { formatAs, isShare } from './results'

interface MetricDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  metric: AnyMetric | null
  /** A name is needed where the metric is found by it. */
  named?: boolean
  onSave: (metric: Metric) => void
  saveLabel?: string
  pending: boolean
  error: Error | null
}

export function MetricDialog({ open, onOpenChange, title, ...form }: MetricDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={title} size="lg">
      <MetricForm {...form} onCancel={() => onOpenChange(false)} />
    </Dialog>
  )
}

type MetricFormProps = Omit<MetricDialogProps, 'open' | 'onOpenChange' | 'title'> & { onCancel: () => void }

function MetricForm({ metric: saved, named = false, onSave, saveLabel = 'Save metric', onCancel, pending, error }: MetricFormProps) {
  const [metric, setMetric] = useState<Metric>(saved === null ? newMetric('funnel') : isOld(saved) ? remake(saved) : saved)
  const [problem, setProblem] = useState<string | null>(null)
  return (
    <Form<{ name: string }>
      error={problem === null ? error : new Error(problem)}
      onSubmit={({ name }) => {
        const { name: _before, ...rest } = metric
        const next = (name.trim() === '' ? rest : { ...rest, name: name.trim() }) as Metric
        const found = metricProblem(next)
        setProblem(found)
        if (found === null) onSave(afterEdit(saved, next))
      }}
    >
      {saved !== null && isOld(saved) && (
        <Banner>
          These are the events of the old metric. Now people count from the moment they saw a variant, so the numbers are not
          those that PostHog had.
        </Banner>
      )}
      <TextField label="Name" name="name" defaultValue={saved?.name ?? ''} required={named} {...(!named && { hint: 'Without one, it is named after its events.' })} />
      <MetricEditor metric={metric} onChange={setMetric} />
      <DialogActions>
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" variant="primary" loading={pending}>
          {saveLabel}
        </Button>
      </DialogActions>
    </Form>
  )
}

/** All about a metric but its name. The page or the dialog around it keeps and saves it. */
export function MetricEditor({ metric, onChange }: { metric: Metric; onChange: (metric: Metric) => void }) {
  const teamId = useTeamId()
  const name = useId()
  return (
    <>
      <RadioGroup
        label="Metric type"
        name={name}
        options={METRIC_TYPES.map(({ value, label, description }) => ({ value, label, hint: description }))}
        value={metric.metric_type}
        onChange={(type) => onChange(withType(metric, type))}
      />
      <p className="text-xs text-muted">Counts only after the exposure event of the experiment, so that all variants are compared fairly.</p>
      <MetricFields teamId={teamId} metric={metric} onChange={onChange} />
      <RecentActivity teamId={teamId} metric={metric} />
      <Field label="Goal" hint="Which direction is an improvement.">
        <Select
          options={[
            { value: 'increase', label: 'Increase' },
            { value: 'decrease', label: 'Decrease' },
          ]}
          value={metric.goal ?? 'increase'}
          onChange={(goal) => onChange({ ...metric, goal })}
        />
      </Field>
      {metric.metric_type === 'mean' && metric.threshold === undefined && (
        <Outliers label="Outlier handling" value={metric} onChange={(limits) => onChange({ ...withoutLimits(metric), ...limits })} />
      )}
      {metric.metric_type === 'ratio' && (
        <>
          <Outliers
            label="Outlier handling of the numerator"
            value={metric.numerator_outlier_handling ?? {}}
            onChange={(limits) => {
              const { numerator_outlier_handling: _before, ...rest } = metric
              onChange(Object.keys(limits).length === 0 ? rest : { ...rest, numerator_outlier_handling: limits })
            }}
          />
          <Outliers
            label="Outlier handling of the denominator"
            value={metric.denominator_outlier_handling ?? {}}
            onChange={(limits) => {
              const { denominator_outlier_handling: _before, ...rest } = metric
              onChange(Object.keys(limits).length === 0 ? rest : { ...rest, denominator_outlier_handling: limits })
            }}
          />
        </>
      )}
      {metric.metric_type !== 'retention' && <Window metric={metric} onChange={onChange} />}
      {!isShare(metric) && (
        <Field label="Value format" hint="Results show the value in this format. The calculation stays the same.">
          <Select
            options={FORMATS}
            value={metric.value_format?.type ?? 'number'}
            onChange={(type) => {
              const { value_format: _before, ...rest } = metric
              onChange(type === 'number' ? rest : { ...rest, value_format: { type } })
            }}
          />
        </Field>
      )}
      <Breakdowns teamId={teamId} metric={metric} onChange={onChange} />
    </>
  )
}

const FORMATS: { value: ValueFormat | 'number'; label: string; description?: string }[] = [
  { value: 'number', label: 'Number' },
  ...(
    [
      ['currency', 'Currency', 12.5],
      ['duration', 'Duration in seconds', 2431],
      ['duration_ms', 'Duration in milliseconds', 1500],
      ['percentage_scaled', 'Percentage from 0 to 1', 0.25],
      ['percentage', 'Percentage from 0 to 100', 25],
    ] as const
  ).map(([value, label, example]) => ({ value, label, description: `${formatNumber(example)} → ${formatAs(value, example)}` })),
]

const withoutLimits = <Kind extends Limits>(metric: Kind): Omit<Kind, keyof Limits> => {
  const { lower_bound_percentile: _lower, upper_bound_percentile: _upper, ignore_zeros: _zeros, ...rest } = metric
  return rest
}

interface OutliersProps {
  label: string
  value: Limits
  /** Gets only what is set. */
  onChange: (limits: Limits) => void
}

/** Values of a person beyond a percentile count as the value there, so that a few people do not decide the result. */
function Outliers({ label, value, onChange }: OutliersProps) {
  const { lower_bound_percentile: lower, upper_bound_percentile: upper, ignore_zeros: zeros } = value
  const set = (next: { lower?: number | undefined; upper?: number | undefined; zeros?: boolean | undefined }) => {
    const all = { lower, upper, zeros, ...next }
    onChange({
      ...(all.lower !== undefined && { lower_bound_percentile: all.lower }),
      ...(all.upper !== undefined && { upper_bound_percentile: all.upper }),
      ...(all.zeros && all.upper !== undefined && { ignore_zeros: true }),
    })
  }
  const bound = (name: string, at: number | undefined, usual: number, change: (next: number | undefined) => void) => (
    <div className="flex flex-wrap items-center gap-2">
      <span className="w-44">
        <Checkbox label={`${name} bound percentile`} checked={at !== undefined} onChange={(checked) => change(checked ? usual : undefined)} />
      </span>
      {at !== undefined && (
        <>
          <span className="w-24">
            <Input
              type="number"
              min={0}
              max={100}
              step="any"
              aria-label={`${name} bound of ${label.toLowerCase()} in percent`}
              value={String(Number((at * 100).toFixed(4)))}
              onValueChange={(text) => change(Math.max(0, Math.min(100, Number(text) || 0)) / 100)}
            />
          </span>
          <span aria-hidden>%</span>
        </>
      )}
    </div>
  )
  return (
    <Group label={label}>
      <p className="text-xs text-muted">Values beyond these percentiles are set to the value at the percentile.</p>
      {bound('Lower', lower, 0.05, (next) => set({ lower: next }))}
      {bound('Upper', upper, 0.95, (next) => set({ upper: next }))}
      {upper !== undefined && (
        <Checkbox
          label="Ignore zeros when calculating the upper bound"
          hint="For values such as revenue, where most people have none."
          checked={zeros ?? false}
          onChange={(next) => set({ zeros: next })}
        />
      )}
    </Group>
  )
}

/** Whether data arrives at all: how often its events happened lately. */
function RecentActivity({ teamId, metric }: { teamId: number; metric: Metric }) {
  const nodes = nodesOf(metric)
  const series = nodes.every(isSeriesComplete)
    ? nodes.map(({ math: _math, math_property: _property, math_property_type: _type, math_hogql: _hogql, ...node }) => ({ ...node, math: 'total' }))
    : null
  // Not for each letter of a filter.
  const settled = useSettled(JSON.stringify(series), 500)
  const nodesToAsk = JSON.parse(settled) as object[] | null
  const spec: QuerySpec | null =
    nodesToAsk === null || nodesToAsk.length === 0
      ? null
      : { query: { kind: 'TrendsQuery', series: nodesToAsk, dateRange: { date_from: '-14d' }, trendsFilter: { display: 'BoldNumber' } } }
  const run = useQueryRun<{ aggregated_value?: number; count?: number }[]>(teamId, spec)
  if (spec === null) return null
  const counts = run.data?.results
  return (
    <section aria-label="Recent activity" aria-busy={run.isRunning} className="rounded-md border border-line px-3 py-2">
      <h2 className="font-medium">Recent activity</h2>
      {run.error ? (
        <p className="text-muted">The events could not be counted: {run.error.message}</p>
      ) : !counts ? (
        <p className="text-muted">Counting events…</p>
      ) : (
        <ul>
          {nodes.map((node, index) => {
            const result = counts[index]
            const count = result?.aggregated_value ?? result?.count ?? 0
            return (
              <li key={index}>
                <strong className="tabular-nums">{formatNumber(count)}</strong> {node.kind === 'ActionsNode' ? 'actions' : 'events'} in the past 14 days
                <span className="text-muted"> · {seriesName(node)}</span>
                {count === 0 && <span className="text-warning"> – nothing arrives, so there would be no result</span>}
              </li>
            )
          })}
        </ul>
      )}
    </section>
  )
}

interface FieldsProps {
  teamId: number
  metric: Metric
  onChange: (metric: Metric) => void
}

function MetricFields({ teamId, metric, onChange }: FieldsProps) {
  switch (metric.metric_type) {
    case 'mean':
      return (
        <>
          <Measure
            teamId={teamId}
            label="Event"
            node={metric.source}
            onChange={(source) => {
              const { threshold: _threshold, ...rest } = metric
              onChange(canHaveThreshold(source.math) ? { ...metric, source } : { ...rest, source })
            }}
          />
          {canHaveThreshold(metric.source.math) && <Threshold metric={metric} onChange={onChange} />}
        </>
      )
    case 'quantile':
      return (
        <>
          <Measure teamId={teamId} plain label="Event" node={metric.source} onChange={(source) => onChange({ ...metric, source })} />
          <Group label="Property to measure">
            <KeyPicker
              teamId={teamId}
              types={['event']}
              onlyNumbers
              label="Property to measure"
              placeholder="Property with a number"
              filter={metric.source.math_property ? { type: 'event', key: metric.source.math_property, operator: 'exact' } : null}
              onPick={(filter) => {
                if (filter.type === 'event') onChange({ ...metric, source: { ...metric.source, math_property: filter.key } })
              }}
            />
          </Group>
          <Field label="Percentile" hint="This share of the events is not above the value.">
            <Select options={PERCENTILES} value={String(metric.quantile)} onChange={(value) => onChange({ ...metric, quantile: Number(value) })} />
          </Field>
        </>
      )
    case 'funnel':
      return (
        <>
          <Group label="Steps after a person saw a variant">
            <SeriesEditor
              teamId={teamId}
              numbered
              math="none"
              addLabel="Add step"
              series={metric.series}
              onChange={(series) => onChange({ ...metric, series: series.filter(isEditableSeries) })}
            />
          </Group>
          <Field label="Order of the steps">
            <Select
              options={[
                { value: 'ordered', label: 'One after the other' },
                { value: 'strict', label: 'With no other step in between' },
                { value: 'unordered', label: 'Any order' },
              ]}
              value={metric.funnel_order_type ?? 'ordered'}
              onChange={(funnel_order_type) => onChange({ ...metric, funnel_order_type })}
            />
          </Field>
        </>
      )
    case 'ratio':
      return (
        <>
          <Measure teamId={teamId} label="Numerator" node={metric.numerator} onChange={(numerator) => onChange({ ...metric, numerator })} />
          <Measure teamId={teamId} label="Denominator" node={metric.denominator} onChange={(denominator) => onChange({ ...metric, denominator })} />
        </>
      )
    case 'retention':
      return <RetentionFields teamId={teamId} metric={metric} onChange={onChange} />
  }
}

function Threshold({ metric, onChange }: { metric: Extract<Metric, { metric_type: 'mean' }>; onChange: (metric: Metric) => void }) {
  const { threshold, ...rest } = metric
  return (
    <div className="flex flex-col gap-2">
      <Checkbox
        label="Set a threshold"
        hint="Reports the percentage of users whose value reaches or exceeds it, not the average value."
        checked={threshold !== undefined}
        onChange={(checked) => {
          const { value_format: _format, ...plain } = withoutLimits(rest)
          onChange(checked ? { ...plain, threshold: 1 } : rest)
        }}
      />
      {threshold !== undefined && (
        <span className="w-32 pl-6.5">
          <Input
            type="number"
            min={0}
            step="any"
            aria-label="Threshold"
            value={Number.isNaN(threshold) ? '' : String(threshold)}
            onValueChange={(text) => onChange({ ...metric, threshold: text === '' ? NaN : Number(text) })}
          />
        </span>
      )}
    </div>
  )
}

function Group({ label, children }: { label: string; children: ReactNode }) {
  return (
    <fieldset className="flex min-w-0 flex-col gap-2">
      <legend className="mb-1 font-medium">{label}</legend>
      {children}
    </fieldset>
  )
}

const MATH = [
  { value: 'total', label: 'Number of events' },
  { value: 'sum', label: 'Sum of a property' },
  { value: 'avg', label: 'Average of a property' },
  { value: 'min', label: 'Smallest value of a property' },
  { value: 'max', label: 'Largest value of a property' },
  { value: 'unique_session', label: 'Number of sessions' },
  { value: 'dau', label: 'Whether it happened' },
  { value: 'hogql', label: 'SQL expression' },
]
const NEEDS_PROPERTY = ['sum', 'avg', 'min', 'max']

function withEntity(node: Node, entity: Entity): Node {
  const { math, math_property, math_property_type, math_hogql, properties } = node
  const kept = Object.fromEntries(
    Object.entries({ math, math_property, math_property_type, math_hogql, properties }).filter(([, value]) => value !== undefined),
  ) as Partial<Node>
  return entity.type === 'action'
    ? ({ ...kept, kind: 'ActionsNode', id: entity.id, name: entity.name })
    : ({ ...kept, kind: 'EventsNode', event: entity.event })
}

interface MeasureProps {
  teamId: number
  label: string
  node: Node
  onChange: (node: Node) => void
  /** Only whether it happened matters. */
  plain?: boolean
}

/** One event or action, how it is counted, and its filters. */
function Measure({ teamId, label, node, onChange, plain = false }: MeasureProps) {
  const math = node.math ?? 'total'
  return (
    <Group label={label}>
      <div className="flex flex-wrap gap-2">
        <div className="w-full sm:w-64">
          <EventPicker
            teamId={teamId}
            aria-label={`Event or action of ${label}`}
            value={
              node.kind === 'ActionsNode'
                ? { type: 'action', id: node.id, name: node.name ?? `Action ${node.id}` }
                : { type: 'event', event: node.event }
            }
            onChange={(entity) => onChange(withEntity(node, entity))}
          />
        </div>
        {!plain && (
          <div className="w-full sm:w-56">
            <Select
              aria-label={`How ${label} is counted`}
              options={MATH}
              value={math}
              onChange={(next) => {
                const { math_property: _property, math_property_type: _type, math_hogql: _hogql, ...rest } = node
                onChange({ ...rest, math: next })
              }}
            />
          </div>
        )}
        {!plain && NEEDS_PROPERTY.includes(math) && (
          <div className="w-full sm:w-56">
            <KeyPicker
              teamId={teamId}
              types={['event']}
              onlyNumbers
              label={`Property of ${label}`}
              placeholder="Property with a number"
              filter={node.math_property ? { type: 'event', key: node.math_property, operator: 'exact' } : null}
              onPick={(filter) => {
                if ('key' in filter && filter.key !== undefined) onChange({ ...node, math_property: String(filter.key) })
              }}
            />
          </div>
        )}
      </div>
      {!plain && math === 'hogql' && (
        <Input
          mono
          aria-label={`SQL expression of ${label}`}
          placeholder="sum(toFloat(properties.price))"
          value={node.math_hogql ?? ''}
          onValueChange={(math_hogql) => onChange({ ...node, math_hogql })}
        />
      )}
      <PropertyFilterEditor
        teamId={teamId}
        filters={node.properties ?? []}
        onChange={(properties) => {
          const { properties: _before, ...rest } = node
          onChange(properties.length === 0 ? rest : { ...rest, properties })
        }}
      />
    </Group>
  )
}

const UNITS: { value: TimeUnit; label: string }[] = [
  { value: 'minute', label: 'minutes' },
  { value: 'hour', label: 'hours' },
  { value: 'day', label: 'days' },
  { value: 'week', label: 'weeks' },
]

const toCount = (text: string) => Math.max(0, Math.min(9999, Math.floor(Number(text) || 0)))

function Window({ metric, onChange }: Omit<FieldsProps, 'teamId'>) {
  const { conversion_window: length, conversion_window_unit: unit, ...rest } = metric
  return (
    <Group label="Conversion window">
      <div className="flex flex-wrap items-center gap-2">
        <div className="w-64">
          <Select
            aria-label="Conversion window"
            options={[
              { value: 'all', label: 'Experiment duration' },
              { value: 'window', label: 'Time from the exposure' },
            ]}
            value={length === undefined ? 'all' : 'window'}
            onChange={(value) =>
              onChange((value === 'all' ? rest : { ...rest, conversion_window: 14, conversion_window_unit: 'day' }))
            }
          />
        </div>
        {length !== undefined && (
          <>
            <div className="w-20">
              <Input
                aria-label="Length"
                type="number"
                min={1}
                value={String(length)}
                onValueChange={(text) => onChange({ ...metric, conversion_window: Math.max(1, toCount(text)) })}
              />
            </div>
            <div className="w-32">
              <Select
                aria-label="Unit"
                options={UNITS}
                value={unit ?? 'day'}
                onChange={(conversion_window_unit) => onChange({ ...metric, conversion_window_unit })}
              />
            </div>
          </>
        )}
      </div>
    </Group>
  )
}

const PERCENTILES = ['0.5', '0.75', '0.9', '0.95', '0.99'].map((value) => ({
  value,
  label: value === '0.5' ? '50 (median)' : String(Number(value) * 100),
}))

/** Results for parts of the people, by what was known when they saw their variant. */
function Breakdowns({ teamId, metric, onChange }: FieldsProps) {
  const breakdowns = metric.breakdownFilter?.breakdowns ?? []
  const set = (next: Breakdown[]) => {
    const { breakdownFilter: _before, ...rest } = metric
    onChange((next.length === 0 ? rest : { ...rest, breakdownFilter: { breakdowns: next } }))
  }
  return (
    <Group label="Breakdowns (optional)">
      {breakdowns.map(({ property }, index) => (
        <div key={`${property}-${index}`} className="flex items-center gap-2">
          <span className="font-mono text-xs">{property}</span>
          <IconButton label={`Remove ${property}`} icon={<X size={14} aria-hidden />} onClick={() => set(breakdowns.toSpliced(index, 1))} />
        </div>
      ))}
      {breakdowns.length < 3 && (
        <KeyPicker
          key={breakdowns.length}
          teamId={teamId}
          types={['event', 'person', 'group']}
          label="Property for parts of the results"
          placeholder="Such as the browser or the country"
          filter={null}
          onPick={(filter) => {
            if (filter.type === 'event' || filter.type === 'person') set([...breakdowns, { type: filter.type, property: filter.key }])
            if (filter.type === 'group') set([...breakdowns, { type: 'group', property: filter.key, group_type_index: filter.group_type_index }])
          }}
        />
      )}
    </Group>
  )
}

function RetentionFields({ teamId, metric, onChange }: FieldsProps & { metric: Extract<Metric, { metric_type: 'retention' }> }) {
  const { start_event: start } = metric
  const fromExposure = start.kind === 'ExperimentExposureNode'
  return (
    <>
      <Field label="Starts when a person">
        <Select
          options={[
            { value: 'exposure', label: 'sees a variant' },
            { value: 'event', label: 'does something' },
          ]}
          value={fromExposure ? 'exposure' : 'event'}
          onChange={(value) => {
            const { start_handling: _before, ...rest } = metric
            onChange(
              value === 'exposure'
                ? { ...rest, start_event: { kind: 'ExperimentExposureNode' } }
                : { ...rest, start_event: { kind: 'EventsNode', event: null }, start_handling: 'first_seen' },
            )
          }}
        />
      </Field>
      {start.kind !== 'ExperimentExposureNode' && (
        <Measure teamId={teamId} plain label="First event" node={start} onChange={(start_event) => onChange({ ...metric, start_event })} />
      )}
      <Measure
        teamId={teamId}
        plain
        label="Comes back with"
        node={metric.completion_event}
        onChange={(completion_event) => onChange({ ...metric, completion_event })}
      />
      <Group label="Between">
        <div className="flex flex-wrap items-center gap-2">
          <div className="w-20">
            <Input
              aria-label="From"
              type="number"
              min={0}
              value={String(metric.retention_window_start)}
              onValueChange={(text) => onChange({ ...metric, retention_window_start: toCount(text) })}
            />
          </div>
          <span>and</span>
          <div className="w-20">
            <Input
              aria-label="To"
              type="number"
              min={0}
              value={String(metric.retention_window_end)}
              onValueChange={(text) => onChange({ ...metric, retention_window_end: toCount(text) })}
            />
          </div>
          <div className="w-32">
            <Select
              aria-label="Unit"
              options={UNITS}
              value={metric.retention_window_unit}
              onChange={(retention_window_unit) => onChange({ ...metric, retention_window_unit })}
            />
          </div>
          <span>later</span>
        </div>
      </Group>
    </>
  )
}
