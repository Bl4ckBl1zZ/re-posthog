import type { QueryRun } from '@/api/query'
import { Combobox } from '@/components/combobox'
import { Field, TextField } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'

import { type InsightFacts, stepChoices } from './insight-facts'
import { columnsOf } from './preview'
import { type AlertValues, isRelative } from './values'

const CONDITIONS = [
  { value: 'absolute_value', label: 'has value' },
  { value: 'relative_increase', label: 'increases by' },
  { value: 'relative_decrease', label: 'decreases by' },
] as const

const MODES = [
  { value: 'threshold', label: 'Threshold', hint: 'Fires when the value leaves the limits that you set.' },
  { value: 'detector', label: 'Anomaly detection', hint: 'Fires when the value is unusual compared with those before it.' },
] as const

const DETECTORS = [
  { value: 'zscore', label: 'Z-Score', description: 'Distance from the average. Good for data that varies evenly.' },
  { value: 'mad', label: 'MAD', description: 'Distance from the median. Good for data with single peaks.' },
  { value: 'iqr', label: 'IQR', description: 'Outside of the usual range, whatever the shape of the data.' },
] as const

const ROWS = [
  { value: 'last_row', label: 'The last row' },
  { value: 'first_row', label: 'The first row' },
  { value: 'any_row', label: 'Any row' },
] as const

interface MonitorProps {
  values: AlertValues
  facts: InsightFacts
  /** The insight as it is now, for the names of its columns. */
  run: QueryRun
  edit: (next: Partial<AlertValues>) => void
}

/** What of the insight is watched, and when it fires. */
export function MonitorFields({ values, facts, run, edit }: MonitorProps) {
  // Unusual values need a line of values before them.
  const canDetect = facts.kind !== 'FunnelsQuery' && (facts.isOverTime || facts.kind === 'HogQLQuery')
  return (
    <div className="grid items-start gap-5 sm:grid-cols-2">
      <section aria-label="What to watch" className="flex min-w-0 flex-col gap-4">
        <h3 className="font-semibold">What to watch</h3>
        <Watched values={values} facts={facts} run={run} edit={edit} />
        <RadioGroup
          label="Alert type"
          name="mode"
          options={canDetect || values.mode === 'detector' ? MODES : MODES.slice(0, 1)}
          value={values.mode}
          onChange={(mode) => edit({ mode })}
        />
      </section>
      <section aria-label="When to fire" className="flex min-w-0 flex-col gap-4">
        <h3 className="font-semibold">When to fire</h3>
        {values.mode === 'detector' ? <DetectorFields values={values} edit={edit} /> : <Limits values={values} facts={facts} edit={edit} />}
      </section>
    </div>
  )
}

function Watched({ values, facts, run, edit }: MonitorProps) {
  if (facts.kind === 'TrendsQuery') {
    if (facts.hasBreakdown) return <Fixed label="Series">Any breakdown value</Fixed>
    if (facts.series.length === 0) return null
    const [only] = facts.series
    if (facts.series.length === 1 && only?.value === values.series) return <Fixed label="Series">{only.label}</Fixed>
    // One that was taken out of the insight stays visible until another is chosen.
    const isKnown = facts.series.some(({ value }) => value === values.series)
    return (
      <Field label="Series" name="config" error={isKnown ? undefined : 'The insight no longer has this series. Choose another one.'}>
        <Select options={facts.series} value={values.series} onChange={(series) => edit({ series })} placeholder="Choose a series" />
      </Field>
    )
  }
  if (facts.kind === 'FunnelsQuery') {
    if (facts.isOverTime) return <Fixed label="Value">Conversion of the whole funnel</Fixed>
    const choices = stepChoices(facts.steps)
    const [only] = choices
    if (choices.length === 1 && only) return <Fixed label="Conversion">{only.label}</Fixed>
    return (
      <Field label="Conversion" name="config" hint={facts.hasBreakdown && 'Any breakdown value can fire.'}>
        <Combobox options={choices} value={values.step} onChange={(step) => edit({ step })} searchPlaceholder="Search steps…" />
      </Field>
    )
  }
  const { all, numbers } = run.data ? columnsOf(run.data) : { all: [], numbers: [] }
  const withOwn = (names: string[], own: string) => (own !== '' && !names.includes(own) ? [own, ...names] : names)
  const isLoading = run.data === undefined && run.error === null
  return (
    <>
      <Field label="Value column" name="config" hint="The column with the number to watch.">
        <Combobox
          options={withOwn(numbers, values.column).map((name) => ({ value: name, label: name }))}
          value={values.column === '' ? (numbers.length === 1 ? numbers[0]! : null) : values.column}
          onChange={(column) => edit({ column })}
          loading={isLoading}
          placeholder="Choose a column…"
          empty="No column has numbers."
        />
      </Field>
      <Field label="Check">
        <Select options={ROWS} value={values.rows as (typeof ROWS)[number]['value']} onChange={(rows) => edit({ rows })} />
      </Field>
      <Field label="Label column" hint="Optional. Its text names the row in the message.">
        <Combobox
          options={[{ value: '', label: 'None' }, ...withOwn(all, values.labelColumn).map((name) => ({ value: name, label: name }))]}
          value={values.labelColumn}
          onChange={(labelColumn) => edit({ labelColumn })}
          loading={isLoading}
        />
      </Field>
    </>
  )
}

/** Something that there is no choice for. */
function Fixed({ label, children }: { label: string; children: string }) {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <span className="font-medium">{label}</span>
      <span className="wrap-anywhere">{children}</span>
    </div>
  )
}

function Limits({ values, facts, edit }: Omit<MonitorProps, 'run'>) {
  const isFunnel = facts.kind === 'FunnelsQuery'
  const canCompare = facts.isOverTime || (facts.kind === 'HogQLQuery' && values.rows !== 'any_row')
  const relative = isRelative(values)
  const unit = isFunnel || (relative && values.percent) ? '%' : ''
  return (
    <>
      <Field label="Fire when it" name="condition">
        <Select
          options={canCompare || relative ? CONDITIONS : CONDITIONS.slice(0, 1)}
          value={values.condition}
          onChange={(condition) => edit({ condition })}
        />
      </Field>
      {relative && !isFunnel && (
        <Field label="Measured in">
          <Select
            options={[
              { value: 'percent', label: '%', description: 'Of the value before' },
              { value: 'number', label: '#', description: 'As a number' },
            ]}
            value={values.percent ? 'percent' : 'number'}
            onChange={(next) => edit({ percent: next === 'percent' })}
          />
        </Field>
      )}
      <div className="grid grid-cols-2 gap-3">
        <TextField
          label={`Less than${unit && ` (${unit})`}`}
          type="number"
          step="any"
          placeholder="No limit"
          value={values.lower}
          onValueChange={(lower) => edit({ lower })}
        />
        <TextField
          label={`More than${unit && ` (${unit})`}`}
          name="threshold"
          type="number"
          step="any"
          placeholder="No limit"
          value={values.upper}
          onValueChange={(upper) => edit({ upper })}
        />
      </div>
      <p className="text-xs text-muted">
        {relative ? 'Compared with the period before. ' : ''}One limit is enough. With both, it fires outside of them.
      </p>
    </>
  )
}

function DetectorFields({ values, edit }: Pick<MonitorProps, 'values' | 'edit'>) {
  return (
    <>
      <Field label="Detector" name="detector_config">
        <Select options={DETECTORS} value={values.detector} onChange={(detector) => edit({ detector })} />
      </Field>
      <div className="grid grid-cols-2 gap-3">
        {values.detector === 'iqr' ? (
          <TextField
            label="IQR multiplier"
            type="number"
            min={0}
            max={100}
            step="any"
            required
            hint="Higher fires less."
            value={values.multiplier}
            onValueChange={(multiplier) => edit({ multiplier })}
          />
        ) : (
          <TextField
            label="Anomaly threshold"
            type="number"
            min={0}
            max={1}
            step="any"
            required
            hint="0 to 1. Higher fires less."
            value={values.sensitivity}
            onValueChange={(sensitivity) => edit({ sensitivity })}
          />
        )}
        <TextField
          label="Window size"
          type="number"
          min={5}
          max={1000}
          required
          hint="How many values before it are compared."
          value={values.window}
          onValueChange={(window) => edit({ window })}
        />
      </div>
      <Switch
        label="Differencing"
        hint="Looks at the change from one value to the next, for data that grows or falls steadily."
        checked={values.differences}
        onChange={(differences) => edit({ differences })}
      />
      <TextField
        label="Smoothing"
        type="number"
        min={0}
        max={30}
        hint="Average of so many values, to look past single peaks. 0 is off."
        value={values.smoothing}
        onValueChange={(smoothing) => edit({ smoothing })}
      />
    </>
  )
}
