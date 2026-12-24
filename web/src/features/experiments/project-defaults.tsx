import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Input } from '@/components/field'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { useFlagDefaults, useSettingsChange } from '@/features/flags/project-settings'

export const LEVELS = ['0.9', '0.95', '0.99'].map((value) => ({ value, label: `${Math.round(Number(value) * 100)}%` }))
export const LOOKBACK = { least: 1, most: 30, usual: 14 }
export const TUNING = { least: 1, most: 1_000_000_000, usual: 5000 }
export const USUAL_EFFECT = 30

const toNumber = (value: unknown, usual: number) => (value === null || value === undefined || !Number.isFinite(Number(value)) ? usual : Number(value))

export interface ExperimentDefaults {
  method: 'bayesian' | 'frequentist'
  /** Between 0 and 1. */
  level: number
  /** In percent. */
  effect: number
  onlyMatured: boolean
  cuped: boolean
  lookback: number
  sequential: boolean
  tuning: number
}

export const readDefaults = (settings: Record<string, unknown> = {}): ExperimentDefaults => ({
  method: settings.default_experiment_stats_method === 'frequentist' ? 'frequentist' : 'bayesian',
  level: toNumber(settings.default_experiment_confidence_level, 0.95),
  effect: toNumber(settings.default_minimum_detectable_effect, USUAL_EFFECT),
  onlyMatured: settings.default_only_count_matured_users === true,
  cuped: settings.default_cuped_enabled === true,
  lookback: toNumber(settings.default_cuped_lookback_days, LOOKBACK.usual),
  sequential: settings.default_sequential_testing_enabled === true,
  tuning: toNumber(settings.default_sequential_tuning_parameter, TUNING.usual),
})

/** What the project wants for its experiments. The usual values until it has loaded. */
export function useExperimentDefaults(teamId: number) {
  const { settings, isPending, error } = useFlagDefaults(teamId)
  return { settings, isPending, error, defaults: readDefaults(settings) }
}

/** The tab of the list with what new experiments start with. Every choice saves at once. */
export function ProjectSettings() {
  const { team, isProjectAdmin } = useCurrentProject()
  const { settings, defaults, error } = useExperimentDefaults(team.id)
  const change = useSettingsChange(team.id)
  if (error && !settings) return <ErrorState error={error} />
  if (!settings) return <LoadingState />
  const off = !isProjectAdmin || change.isPending
  const save = (next: Record<string, unknown>) => change.mutate(next, { onSuccess: () => toast.success('Settings saved') })
  return (
    <div className="flex max-w-3xl flex-col gap-8">
      {!isProjectAdmin && <Banner>Only admins of the project can change these settings.</Banner>}
      {change.error && <Banner tone="danger">{change.error.message}</Banner>}
      <Section title="Statistical analysis" about="Defaults for new experiments in this project. Each setting can be overridden per experiment.">
        <Item label="Statistical method" about="The statistical method used to analyze results.">
          <Select
            inline
            aria-label="Statistical method"
            options={[
              { value: 'bayesian', label: 'Bayesian' },
              { value: 'frequentist', label: 'Frequentist' },
            ]}
            value={defaults.method}
            disabled={off}
            onChange={(method) => save({ default_experiment_stats_method: method })}
          />
        </Item>
        <Item label="Confidence level" about="Higher confidence levels reduce false positives but require more data.">
          <Select
            inline
            aria-label="Confidence level"
            options={LEVELS}
            value={String(defaults.level)}
            disabled={off}
            onChange={(level) => save({ default_experiment_confidence_level: Number(level) })}
          />
        </Item>
        <Item
          label="Minimum detectable effect"
          about="The smallest effect size you want to detect with statistical significance. Lower values require more data and longer run times."
        >
          <NumberSetting
            key={defaults.effect}
            label="Minimum detectable effect"
            unit="%"
            value={defaults.effect}
            least={1}
            most={100}
            disabled={off}
            onSave={(effect) => save({ default_minimum_detectable_effect: effect })}
          />
        </Item>
        <Item
          label="Conversion window"
          about="When enabled, new experiments exclude participants whose conversion or retention window hasn't elapsed yet."
        >
          <Switch
            label="Require completed conversion or retention window"
            checked={defaults.onlyMatured}
            disabled={off}
            onChange={(checked) => save({ default_only_count_matured_users: checked })}
          />
        </Item>
      </Section>
      <Section
        title="CUPED variance reduction"
        about="CUPED uses pre-experiment data to detect significant effects faster on supported metrics. Can be overridden per experiment."
      >
        <Switch label="Enable CUPED by default" checked={defaults.cuped} disabled={off} onChange={(checked) => save({ default_cuped_enabled: checked })} />
        <Item
          label="Lookback window"
          about={`Number of days before the experiment start to use as the pre-experiment window. Must be between ${LOOKBACK.least} and ${LOOKBACK.most} days.`}
        >
          <NumberSetting
            key={defaults.lookback}
            label="Lookback window"
            unit="days"
            value={defaults.lookback}
            least={LOOKBACK.least}
            most={LOOKBACK.most}
            disabled={off}
            onSave={(days) => save({ default_cuped_lookback_days: days })}
          />
        </Item>
      </Section>
      <Section
        title="Sequential testing"
        about="Sequential testing produces always-valid p-values that are robust to peeking. Confidence intervals are wider in exchange. Only applies to the frequentist statistical method. Can be overridden per experiment."
      >
        <Switch
          label="Enable sequential testing by default"
          checked={defaults.sequential}
          disabled={off}
          onChange={(checked) => save({ default_sequential_testing_enabled: checked })}
        />
        <Item
          label="Tuning parameter"
          about="Roughly the sample size at which the always-valid confidence sequence is tightest. Set close to the expected total sample size of new experiments to minimize the width penalty."
        >
          <NumberSetting
            key={defaults.tuning}
            label="Tuning parameter"
            value={defaults.tuning}
            least={TUNING.least}
            most={TUNING.most}
            disabled={off}
            onSave={(tuning) => save({ default_sequential_tuning_parameter: tuning })}
          />
        </Item>
      </Section>
    </div>
  )
}

function Section({ title, about, children }: { title: string; about: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex flex-col gap-4">
      <div>
        <h2 className="text-base font-semibold">{title}</h2>
        <p className="text-muted">{about}</p>
      </div>
      {children}
    </section>
  )
}

function Item({ label, about, children }: { label: string; about: string; children: ReactNode }) {
  return (
    <div className="flex flex-col items-start gap-1.5">
      <span className="font-medium">{label}</span>
      <p className="text-muted">{about}</p>
      {children}
    </div>
  )
}

interface NumberSettingProps {
  label: string
  value: number
  least: number
  most: number
  unit?: string
  disabled: boolean
  onSave: (value: number) => void
}

/** A whole number with its own button. Give it a `key` with the value. */
function NumberSetting({ label, value, least, most, unit, disabled, onSave }: NumberSettingProps) {
  const [text, setText] = useState(String(value))
  const next = Number(text)
  const isWrong = text === '' || !Number.isInteger(next) || next < least || next > most
  return (
    <form
      className="flex items-center gap-2"
      onSubmit={(event) => {
        event.preventDefault()
        if (!isWrong && next !== value) onSave(next)
      }}
    >
      <span className="w-32">
        <Input type="number" min={least} max={most} step={1} aria-label={label} value={text} disabled={disabled} onValueChange={setText} />
      </span>
      {unit}
      <Button
        type="submit"
        disabledReason={disabled ? undefined : isWrong ? `Enter a whole number from ${least} to ${most}` : next === value ? 'No changes to save' : undefined}
        disabled={disabled}
      >
        Save
      </Button>
    </form>
  )
}
