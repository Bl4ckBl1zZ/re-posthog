import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Select } from '@/components/select'
import { EventPicker } from '@/components/series/event-picker'
import { Switch } from '@/components/switch'

import { type Experiment, type ExperimentChange, holdoutsQuery, variantsOf } from './api'
import { VariantsEditor, variantsProblem } from './variants-editor'

interface SettingsDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  experiment: Experiment
  onSave: (change: ExperimentChange) => void
  pending: boolean
  error: Error | null
}

export function SettingsDialog({ open, onOpenChange, ...form }: SettingsDialogProps) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="Settings of the experiment" size="lg">
      <SettingsForm {...form} onCancel={() => onOpenChange(false)} />
    </Dialog>
  )
}

const NONE = 'none'
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b)

function SettingsForm({ experiment, onSave, onCancel, pending, error }: Omit<SettingsDialogProps, 'open' | 'onOpenChange'> & { onCancel: () => void }) {
  const teamId = useTeamId()
  const isDraft = experiment.status === 'draft'
  const holdouts = useQuery(holdoutsQuery(teamId))
  const [variants, setVariants] = useState(variantsOf(experiment))
  const [criteria, setCriteria] = useState(experiment.exposure_criteria)
  const [stats, setStats] = useState(experiment.stats_config)
  const [holdout, setHoldout] = useState(experiment.holdout_id)
  const [problem, setProblem] = useState<string | null>(null)
  const isFrequentist = stats.method === 'frequentist'
  const level = isFrequentist ? 1 - (stats.frequentist?.alpha ?? 0.05) : (stats.bayesian?.ci_level ?? 0.95)
  const config = criteria.exposure_config
  const isDefault = !config || config.event === '$feature_flag_called' || config.event === '$experiment_exposure'
  const setLevel = (text: string) => {
    const next = Number(text)
    setStats(
      isFrequentist
        ? { ...stats, frequentist: { ...stats.frequentist, alpha: Number((1 - next).toFixed(4)) } }
        : { ...stats, bayesian: { ...stats.bayesian, ci_level: next } },
    )
  }
  const share = String(experiment.feature_flag.filters.groups[0]?.rollout_percentage ?? 100)
  const baselines = variants.map(({ key }) => key)
  return (
    <Form<{ name: string; description: string; rollout?: string }>
      error={problem === null ? error : new Error(problem)}
      onSubmit={({ name, description, rollout }) => {
        const found = isDraft ? variantsProblem(variants) : null
        setProblem(found)
        if (found !== null) return
        const change: ExperimentChange = {}
        if (name !== experiment.name) change.name = name
        if (description !== (experiment.description ?? '')) change.description = description
        if (!same(criteria, experiment.exposure_criteria)) change.exposure_criteria = criteria
        if (!same(stats, experiment.stats_config)) change.stats_config = stats
        if (holdout !== experiment.holdout_id) change.holdout_id = holdout
        if (isDraft && (!same(variants, variantsOf(experiment)) || rollout !== share)) {
          change.feature_flag = {
            filters: { multivariate: { variants }, groups: [{ rollout_percentage: Number(rollout) }] },
          }
        }
        onSave(change)
      }}
    >
      <TextField label="Name" name="name" required defaultValue={experiment.name} />
      <Field label="Hypothesis" name="description">
        <TextArea rows={3} defaultValue={experiment.description ?? ''} />
      </Field>
      {isDraft && (
        <>
          <VariantsEditor variants={variants} onChange={setVariants} />
          <TextField label="Share of people who take part, in percent" name="rollout" type="number" min={0} max={100} step="any" required defaultValue={share} />
          <Field label="Holdout" hint="People who are kept out of this and other experiments.">
            <Select
              options={[
                { value: NONE, label: 'None' },
                ...(holdouts.data?.results ?? []).map(({ id, name, filters }) => ({
                  value: String(id),
                  label: `${name} (${filters[0]?.rollout_percentage ?? 0}%)`,
                })),
              ]}
              value={holdout === null ? NONE : String(holdout)}
              onChange={(value) => setHoldout(value === NONE ? null : Number(value))}
            />
          </Field>
        </>
      )}
      <Field label="A person takes part when" hint={isDefault ? undefined : 'The event needs the variant in the property $feature/ with the key of the flag.'}>
        <Select
          options={[
            { value: 'flag', label: 'their app asks for the flag' },
            { value: 'event', label: 'another event happens' },
          ]}
          value={isDefault ? 'flag' : 'event'}
          onChange={(value) => {
            const { exposure_config: _config, activation_config: _activation, ...rest } = criteria
            setCriteria(
              value === 'flag'
                ? rest
                : { ...rest, exposure_config: { kind: 'ExperimentEventExposureConfig', event: '$pageview', properties: [] } },
            )
          }}
        />
      </Field>
      {!isDefault && (
        <EventPicker
          teamId={teamId}
          onlyNamed
          onlyEvents
          aria-label="Exposure event"
          value={{ type: 'event', event: config.event ?? null }}
          onChange={(entity) => {
            if (entity.type === 'event' && entity.event !== null) {
              setCriteria({ ...criteria, exposure_config: { ...config, event: entity.event } })
            }
          }}
        />
      )}
      <Field label="People who saw several variants">
        <Select
          options={[
            { value: 'exclude', label: 'do not count' },
            { value: 'first_seen', label: 'count for the first one' },
          ]}
          value={criteria.multiple_variant_handling ?? 'exclude'}
          onChange={(multiple_variant_handling) => setCriteria({ ...criteria, multiple_variant_handling })}
        />
      </Field>
      <Switch
        label="Leave out internal and test users"
        checked={criteria.filterTestAccounts ?? true}
        onChange={(filterTestAccounts) => setCriteria({ ...criteria, filterTestAccounts })}
      />
      <div className="flex flex-wrap gap-4">
        <div className="min-w-48 flex-1">
          <Field label="Statistics">
            <Select
              options={[
                { value: 'bayesian', label: 'Bayesian: chance to win' },
                { value: 'frequentist', label: 'Frequentist: p-value' },
              ]}
              value={stats.method ?? 'bayesian'}
              onChange={(method) => setStats({ ...stats, method })}
            />
          </Field>
        </div>
        <div className="min-w-32 flex-1">
          <Field label="Certainty">
            <Select
              options={['0.9', '0.95', '0.99'].map((value) => ({ value, label: `${Number(value) * 100}%` }))}
              value={String(Number(level.toFixed(4)))}
              onChange={setLevel}
            />
          </Field>
        </div>
        <div className="min-w-32 flex-1">
          <Field label="Baseline">
            <Select
              options={baselines.map((value) => ({ value, label: value }))}
              value={stats.baseline_variant_key ?? (baselines.includes('control') ? 'control' : (baselines[0] ?? ''))}
              onChange={(baseline_variant_key) => setStats({ ...stats, baseline_variant_key })}
            />
          </Field>
        </div>
      </div>
      {isFrequentist && (
        <Switch
          label="Sequential testing"
          hint="Stays correct if you look at the results every day, but needs more people."
          checked={stats.frequentist?.sequential_testing_enabled ?? false}
          onChange={(sequential_testing_enabled) =>
            setStats({ ...stats, frequentist: { ...stats.frequentist, sequential_testing_enabled } })
          }
        />
      )}
      <Switch
        label="Use what people did before (CUPED)"
        hint="Makes the results of means and of funnels in order more exact."
        checked={stats.cuped?.enabled ?? false}
        onChange={(enabled) => setStats({ ...stats, cuped: { ...stats.cuped, enabled } })}
      />
      <DialogActions>
        <Button onClick={onCancel}>Cancel</Button>
        <Button type="submit" variant="primary" loading={pending}>
          Save settings
        </Button>
      </DialogActions>
    </Form>
  )
}
