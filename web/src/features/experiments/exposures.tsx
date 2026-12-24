import { ChevronDown, ChevronRight, Flag, MousePointerClick, Pencil } from 'lucide-react'
import { useId, useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject, useTeamId } from '@/app/session'
import { TimeSeriesChart, type TrendResult } from '@/charts'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Field } from '@/components/field'
import { PropertyFilterEditor } from '@/components/property-filter'
import { isComplete, type PropertyFilter } from '@/components/property-filter/filter'
import { QueryView } from '@/components/query-view'
import { Select } from '@/components/select'
import { type Entity, EventPicker } from '@/components/series/event-picker'
import { EmptyState } from '@/components/states'
import { Switch } from '@/components/switch'
import { AskDialog } from '@/features/flags/ask-dialog'
import { Cards } from '@/features/flags/cards'
import { formatNumber } from '@/lib/format'

import { type Experiment, type ExposureCriteria, type Exposures, exposureSpec } from './api'
import { useChange } from './experiment-actions'
import { Findings } from './findings'
import { customExposure } from './links'

const MULTIPLE = '$multiple'

const percentOf = (count: number, total: number) => (total === 0 ? '0%' : `${((count / total) * 100).toFixed(1)}%`)

/** Who saw a variant: the numbers in the head, and more once it is open. */
export function ExposuresCard({ experiment }: { experiment: Experiment }) {
  const { team } = useCurrentProject()
  const [isOpen, setOpen] = useState(false)
  const [isEditing, setEditing] = useState(false)
  const id = useId()
  const isLaunched = experiment.start_date !== null
  const run = useQueryRun<Exposures>(team.id, isLaunched ? exposureSpec(experiment.id, experiment.version) : null)
  const totals = Object.entries(run.data?.results.total_exposures ?? {})
  const total = totals.reduce((sum, [, count]) => sum + count, 0)
  const { holdout, excluded_variants: excluded } = experiment
  const head = !isLaunched ? 'Not launched' : run.data ? formatNumber(total) : run.error ? 'Not loaded' : 'Loading…'
  return (
    <section aria-label="Exposures" className="rounded-lg border border-line bg-surface">
      <h2>
        <button
          type="button"
          aria-expanded={isOpen}
          aria-controls={id}
          onClick={() => setOpen(!isOpen)}
          className="flex w-full items-center gap-2 rounded-lg px-4 py-3 text-left hover:bg-raised"
        >
          {isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
          <span className="font-semibold">Exposures</span>
          <span className="tabular-nums">{head}</span>
          <span className="flex min-w-0 flex-1 flex-wrap justify-end gap-x-3 text-xs text-muted">
            {total > 0 &&
              totals.map(([key, count]) => (
                <span key={key}>
                  <span className="font-mono">{key === MULTIPLE ? 'multiple' : key}</span> <span className="tabular-nums">{percentOf(count, total)}</span>
                </span>
              ))}
          </span>
        </button>
      </h2>
      {(holdout || excluded.length > 0) && (
        <p className="px-4 pb-3 text-xs text-muted">
          {holdout && `Holdout: ${holdout.name} (${holdout.filters[0]?.rollout_percentage ?? 0}%). `}
          {excluded.length > 0 && `Not in the analysis: ${excluded.join(', ')}.`}
        </p>
      )}
      <div id={id} hidden={!isOpen} className="border-t border-line">
        {isOpen && (
          <div className="flex flex-col gap-4 p-4">
            <Criteria experiment={experiment} onEdit={() => setEditing(true)} />
            {isLaunched ? (
              <QueryView run={run} minHeight="16rem">
                {({ results, last_refresh, timezone }) => <Chart exposures={results} computedAt={last_refresh} timezone={timezone} />}
              </QueryView>
            ) : (
              <p className="text-muted">Exposures are here once the experiment runs.</p>
            )}
          </div>
        )}
      </div>
      {isEditing && <CriteriaDialog experiment={experiment} onClose={() => setEditing(false)} />}
    </section>
  )
}

function Criteria({ experiment, onEdit }: { experiment: Experiment; onEdit: () => void }) {
  const { exposure_criteria: criteria } = experiment
  const custom = customExposure(experiment)
  const facts = [
    custom ? `Custom event: ${custom.event ?? `action ${custom.id}`}` : 'Default event: $feature_flag_called',
    criteria.activation_config ? 'With an activation event' : null,
    criteria.multiple_variant_handling === 'first_seen' ? 'Several variants: the first one counts' : 'Several variants: excluded',
    (criteria.filterTestAccounts ?? true) ? 'Without internal and test users' : 'With internal and test users',
  ]
  return (
    <div>
      <div className="flex items-center gap-1">
        <h3 className="font-medium">Exposure criteria</h3>
        <IconButton size="sm" label="Edit exposure criteria" icon={<Pencil size={14} aria-hidden />} onClick={onEdit} />
      </div>
      <ul className="text-muted">
        {facts.map((fact) => fact && <li key={fact}>{fact}</li>)}
      </ul>
    </div>
  )
}

function Chart({ exposures, computedAt, timezone }: { exposures: Exposures; computedAt: string; timezone: string }) {
  const { timeseries, total_exposures: totals, health_findings: findings } = exposures
  const total = Object.values(totals).reduce((sum, count) => sum + count, 0)
  if (total === 0) {
    // A day after the launch, this warning says the same and what helps.
    if (findings.some(({ code }) => code === 'zero_exposures')) return <Findings findings={findings} />
    return (
      <>
        <Findings findings={findings} />
        <EmptyState title="No exposures yet">
          People appear here when your code asks for the flag and the SDK sends <code>$feature_flag_called</code>.
        </EmptyState>
      </>
    )
  }
  const lines: TrendResult[] = timeseries
    .filter(({ variant }) => variant !== MULTIPLE)
    .map(({ variant, days, exposure_counts: data }, order) => ({ label: variant, days, data, count: totals[variant] ?? 0, order }))
  return (
    <div className="flex flex-col gap-3">
      <Findings findings={findings} />
      <TimeSeriesChart title="People who saw each variant" results={lines} interval="day" timezone={timezone} computedAt={computedAt} height={200} />
      <table className="w-full">
        <caption className="pb-1 text-left font-medium">Total exposures</caption>
        <thead>
          <tr className="border-b border-line text-left text-xs text-muted">
            <th scope="col" className="py-1.5 font-medium">
              Variant
            </th>
            <th scope="col" className="py-1.5 text-right font-medium">
              Exposures
            </th>
            <th scope="col" className="py-1.5 text-right font-medium">
              %
            </th>
          </tr>
        </thead>
        <tbody>
          {Object.entries(totals).map(([key, count]) => (
            <tr key={key} className="border-b border-line">
              <th scope="row" className="py-1.5 text-left font-normal">
                <span className="font-mono text-xs">{key}</span>
                {key === MULTIPLE && <span className="text-muted"> (excluded from analysis)</span>}
              </th>
              <td className="py-1.5 text-right tabular-nums">{formatNumber(count)}</td>
              <td className="py-1.5 text-right tabular-nums">{percentOf(count, total)}</td>
            </tr>
          ))}
          <tr>
            <th scope="row" className="py-1.5 text-left font-medium">
              Total
            </th>
            <td className="py-1.5 text-right font-medium tabular-nums">{formatNumber(total)}</td>
            <td className="py-1.5 text-right font-medium">100%</td>
          </tr>
        </tbody>
      </table>
    </div>
  )
}

const isCustom = ({ exposure_config: config }: ExposureCriteria) =>
  Boolean(config && config.event !== '$feature_flag_called' && config.event !== '$experiment_exposure')

/** What the page has to say before it is saved, or `null`. */
export function criteriaProblem(criteria: ExposureCriteria): string | null {
  const { exposure_config: config } = criteria
  if (!isCustom(criteria) || !config) return null
  return config.event || config.id !== undefined ? null : 'Choose the event that says that somebody saw a variant.'
}

/** Without filters that are not finished. */
export function readyCriteria(criteria: ExposureCriteria): ExposureCriteria {
  const { exposure_config: config } = criteria
  if (!config) return criteria
  return { ...criteria, exposure_config: { ...config, properties: ((config.properties ?? []) as PropertyFilter[]).filter(isComplete) } }
}

interface CriteriaFieldsProps {
  criteria: ExposureCriteria
  onChange: (criteria: ExposureCriteria) => void
  flagKey: string
}

export function CriteriaFields({ criteria, onChange, flagKey }: CriteriaFieldsProps) {
  const teamId = useTeamId()
  const { exposure_config: config } = criteria
  const custom = isCustom(criteria) && config ? config : null
  const entity: Entity | null =
    custom === null
      ? null
      : custom.id !== undefined
        ? { type: 'action', id: custom.id, name: custom.name ?? `Action ${custom.id}` }
        : custom.event
          ? { type: 'event', event: custom.event }
          : null
  const properties = (custom?.properties ?? []) as PropertyFilter[]
  return (
    <div className="flex flex-col gap-4">
      <Cards
        label="Exposure event"
        hint="Decides when a person enters the analysis."
        options={[
          { value: 'default', label: 'Default', icon: <Flag size={16} aria-hidden />, description: 'Uses $feature_flag_called, which the SDK sends when your code asks for the flag.' },
          { value: 'custom', label: 'Custom', icon: <MousePointerClick size={16} aria-hidden />, description: 'Uses an event or an action of your own, for more exact exposure.' },
        ]}
        value={custom ? 'custom' : 'default'}
        onChange={(value) => {
          if (value === (custom ? 'custom' : 'default')) return
          const { exposure_config: _config, activation_config: _activation, ...rest } = criteria
          onChange(value === 'default' ? rest : { ...rest, exposure_config: { kind: 'ExperimentEventExposureConfig', event: '', properties: [] } })
        }}
      />
      {custom && (
        <div className="flex flex-col gap-2 rounded-md border border-line p-3">
          <EventPicker
            teamId={teamId}
            onlyNamed
            aria-label="Exposure event"
            value={entity}
            onChange={(next) => {
              if (next.type === 'action') onChange({ ...criteria, exposure_config: { kind: 'ActionsNode', id: next.id, name: next.name, properties } })
              else if (next.event !== null) onChange({ ...criteria, exposure_config: { kind: 'ExperimentEventExposureConfig', event: next.event, properties } })
            }}
          />
          <PropertyFilterEditor teamId={teamId} filters={properties} onChange={(next) => onChange({ ...criteria, exposure_config: { ...custom, properties: next } })} />
          <p className="text-xs text-muted">
            The event needs the property <code>$feature/{flagKey || '<flag key>'}</code> with the variant. Our SDKs add it by themselves.
          </p>
        </div>
      )}
      {!custom && criteria.activation_config != null && (
        <Banner>
          People also need an activation event before they count. It was set through the API.{' '}
          <Button
            size="sm"
            onClick={() => {
              const { activation_config: _activation, ...rest } = criteria
              onChange(rest)
            }}
          >
            Remove it
          </Button>
        </Banner>
      )}
      <Field label="Multiple variant handling" hint="What to do with people who saw more than one variant.">
        <Select
          options={[
            { value: 'exclude', label: 'Exclude from analysis' },
            { value: 'first_seen', label: 'Use first seen variant' },
          ]}
          value={criteria.multiple_variant_handling ?? 'exclude'}
          onChange={(multiple_variant_handling) => onChange({ ...criteria, multiple_variant_handling })}
        />
      </Field>
      <Switch
        label="Filter out internal and test users"
        checked={criteria.filterTestAccounts ?? true}
        onChange={(filterTestAccounts) => onChange({ ...criteria, filterTestAccounts })}
      />
    </div>
  )
}

function CriteriaDialog({ experiment, onClose }: { experiment: Experiment; onClose: () => void }) {
  const [criteria, setCriteria] = useState(experiment.exposure_criteria)
  const change = useChange(experiment)
  const problem = criteriaProblem(criteria)
  return (
    <AskDialog
      open
      size="lg"
      onClose={onClose}
      title="Edit exposure criteria"
      error={change.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={change.isPending}
            disabledReason={problem ?? undefined}
            onClick={() => change.mutate({ exposure_criteria: readyCriteria(criteria) }, { onSuccess: onClose })}
          >
            Save
          </Button>
        </>
      }
    >
      <CriteriaFields criteria={criteria} onChange={setCriteria} flagKey={experiment.feature_flag_key} />
    </AskDialog>
  )
}
