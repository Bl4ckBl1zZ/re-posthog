import { useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Pencil } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Field, Input } from '@/components/field'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { Checkbox } from '@/components/switch'
import { TagEditor } from '@/components/tag-editor'
import { toast } from '@/components/toast'
import { displayName } from '@/features/auth/api'
import { AskDialog } from '@/features/flags/ask-dialog'
import { PickMany } from '@/features/flags/pick-many'
import { membersQuery } from '@/features/settings/api'

import { analysedVariants, baselineOf, type Experiment, type ExperimentChange, type StatsConfig } from './api'
import { useChange } from './experiment-actions'
import { inPercent, levelOf, methodOf } from './meta-bar'
import { LEVELS, LOOKBACK, TUNING, useExperimentDefaults } from './project-defaults'

/** How the results are calculated. Small choices save at once. */
export function SettingsTab({ experiment }: { experiment: Experiment }) {
  const { team, organization } = useCurrentProject()
  const { defaults } = useExperimentDefaults(team.id)
  const members = useQuery(membersQuery(organization.id))
  const [asking, setAsking] = useState<'statistics' | 'cuped' | null>(null)
  const change = useChange(experiment)
  const save = (next: ExperimentChange) =>
    change.mutate(next, {
      onSuccess: () => toast.success('Experiment saved'),
      onError: (error) => toast.error('The experiment was not saved', error.message),
    })
  const { stats_config: stats, notify_user_ids: notified } = experiment
  const isFrequentist = stats.method === 'frequentist'
  const cuped = stats.cuped?.enabled ?? defaults.cuped
  const sequential = stats.frequentist?.sequential_testing_enabled ?? defaults.sequential
  const people = members.data ?? []
  // Somebody who left stays in the list until it is saved without them.
  const known = notified.filter((id) => people.every(({ user_id: one }) => one !== id)).map((value) => ({ value, label: `User ${value}` }))
  return (
    <div className="flex max-w-3xl flex-col gap-7">
      <Section title="Tags">
        <TagEditor tags={experiment.tags} onChange={(tags) => change.mutateAsync({ tags })} />
      </Section>
      <Section
        title="Statistics"
        about="The method and the confidence level that decide what counts as significant."
        action={<IconButton size="sm" label="Edit the statistics" icon={<Pencil size={14} aria-hidden />} onClick={() => setAsking('statistics')} />}
      >
        <p>
          {methodOf(experiment)} / {inPercent(levelOf(experiment))}
          {isFrequentist && sequential && ' / Sequential testing'}
        </p>
      </Section>
      <Section
        title="CUPED variance reduction"
        about="Uses what people did before the experiment to find significant effects faster on supported metrics."
        action={<IconButton size="sm" label="Edit CUPED" icon={<Pencil size={14} aria-hidden />} onClick={() => setAsking('cuped')} />}
      >
        <p className="flex items-center gap-2">
          <Badge {...(cuped && { tone: 'success' as const })}>{cuped ? 'Enabled' : 'Disabled'}</Badge>
          {stats.cuped?.enabled === undefined && <span className="text-muted">Project default</span>}
          {cuped && <span>{stats.cuped?.lookback_days ?? defaults.lookback}-day lookback</span>}
        </p>
      </Section>
      <Section title="Baseline variant" about="The variant all others are compared against.">
        <span className="w-64">
          <Select
            aria-label="Baseline variant"
            options={analysedVariants(experiment).map(({ key }) => ({ value: key, label: key }))}
            value={baselineOf(experiment)}
            disabled={change.isPending}
            onChange={(baseline_variant_key) => save({ stats_config: { ...stats, baseline_variant_key } })}
          />
        </span>
      </Section>
      <Section title="Conversion windows" about="Excludes participants whose conversion or retention window hasn't elapsed yet, so that late results do not look worse than they are.">
        <Checkbox
          label="Require completed conversion or retention window"
          checked={experiment.only_count_matured_users}
          disabled={change.isPending}
          onChange={(only_count_matured_users) => save({ only_count_matured_users })}
        />
      </Section>
      <Section title="Notifications" about="Get notified when a metric reaches significance.">
        <PickMany
          label="People to notify"
          none="Nobody"
          options={[...people.map(({ user, user_id: value }) => ({ value, label: displayName(user) })), ...known]}
          values={notified}
          onChange={(notify_user_ids) => save({ notify_user_ids })}
        />
        <p className="text-xs text-muted">They get an e-mail, once for each metric and variant.</p>
      </Section>
      {asking === 'statistics' && <StatisticsDialog experiment={experiment} onClose={() => setAsking(null)} />}
      {asking === 'cuped' && <CupedDialog experiment={experiment} onClose={() => setAsking(null)} />}
    </div>
  )
}

interface SectionProps {
  title: string
  about?: string
  action?: ReactNode
  children: ReactNode
}
function Section({ title, about, action, children }: SectionProps) {
  return (
    // No landmark: they are many, and one has the name of the news at the edge of the window.
    <div role="group" aria-label={title} className="flex flex-col items-start gap-1.5">
      <div className="flex items-center gap-1">
        <h2 className="text-base font-semibold">{title}</h2>
        {action}
      </div>
      {about && <p className="text-muted">{about}</p>}
      {children}
    </div>
  )
}

function ProjectLink() {
  const { team } = useCurrentProject()
  return (
    <p className="text-xs text-muted">
      The default is in the{' '}
      <Link className="text-accent hover:underline" to="/project/$teamId/experiments" params={{ teamId: team.id }} search={{ tab: 'settings' }}>
        settings of the project
      </Link>
      .
    </p>
  )
}

type Choice = 'default' | 'on' | 'off'
const choiceOf = (value: boolean | undefined): Choice => (value === undefined ? 'default' : value ? 'on' : 'off')
const choices = (isOn: boolean) => [
  { value: 'default' as const, label: `Use project default (${isOn ? 'enabled' : 'disabled'})` },
  { value: 'on' as const, label: 'Enabled' },
  { value: 'off' as const, label: 'Disabled' },
]

/** A whole number within limits, or `undefined`. */
function wholeNumber(text: string, { least, most }: { least: number; most: number }): number | undefined {
  const value = Number(text)
  return text !== '' && Number.isInteger(value) && value >= least && value <= most ? value : undefined
}

interface StatsDialogProps {
  experiment: Experiment
  onClose: () => void
}

const EXPLAINED: Record<string, string> = {
  '0.9': 'Needs less data, but one in ten results can be wrong by chance.',
  '0.95': 'The usual choice: one in twenty results can be wrong by chance.',
  '0.99': 'The surest, but needs much more data.',
}

function StatisticsDialog({ experiment, onClose }: StatsDialogProps) {
  const { team } = useCurrentProject()
  const { defaults } = useExperimentDefaults(team.id)
  const { stats_config: stats } = experiment
  const [method, setMethod] = useState(stats.method ?? 'bayesian')
  const [level, setLevel] = useState(String(levelOf(experiment)))
  const [sequential, setSequential] = useState(choiceOf(stats.frequentist?.sequential_testing_enabled))
  const [tuning, setTuning] = useState(String(stats.frequentist?.sequential_tuning_parameter ?? defaults.tuning))
  const change = useChange(experiment)
  const parameter = wholeNumber(tuning, TUNING)
  const needsTuning = method === 'frequentist' && sequential === 'on'
  const next = (): StatsConfig => {
    if (method === 'bayesian') return { ...stats, method, bayesian: { ...stats.bayesian, ci_level: Number(level) } }
    const { sequential_testing_enabled: _enabled, sequential_tuning_parameter: _parameter, ...rest } = stats.frequentist ?? {}
    return {
      ...stats,
      method,
      frequentist: {
        ...rest,
        alpha: Number((1 - Number(level)).toFixed(4)),
        ...(sequential !== 'default' && { sequential_testing_enabled: sequential === 'on' }),
        ...(needsTuning && parameter !== undefined && { sequential_tuning_parameter: parameter }),
      },
    }
  }
  const levels = LEVELS.some(({ value }) => value === level) ? LEVELS : [...LEVELS, { value: level, label: inPercent(Number(level)) }]
  return (
    <AskDialog
      open
      onClose={onClose}
      title="Statistics configuration"
      error={change.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={change.isPending}
            disabledReason={needsTuning && parameter === undefined ? `Enter a whole number from ${TUNING.least} on` : undefined}
            onClick={() => change.mutate({ stats_config: next() }, { onSuccess: onClose })}
          >
            Save
          </Button>
        </>
      }
    >
      <RadioGroup
        label="Statistical method"
        name="method"
        options={[
          { value: 'bayesian', label: 'Bayesian', hint: 'Says how likely each variant is better. Easy to read, also while the experiment runs.' },
          { value: 'frequentist', label: 'Frequentist', hint: 'Says with a p-value how likely a difference like this is by chance alone.' },
        ]}
        value={method}
        onChange={setMethod}
      />
      <Field label="Confidence level" hint={EXPLAINED[level]}>
        <Select options={levels} value={level} onChange={setLevel} />
      </Field>
      {method === 'frequentist' && (
        <>
          <RadioGroup label="Sequential testing" name="sequential" options={choices(defaults.sequential)} value={sequential} onChange={setSequential} />
          <p className="text-xs text-muted">Stays correct if you look at the results every day. The confidence intervals are wider in exchange.</p>
          {needsTuning && (
            <Field label="Tuning parameter" hint="About the number of people at which the interval is tightest. Set it close to the sample size that you expect.">
              <Input type="number" min={TUNING.least} max={TUNING.most} step={1} value={tuning} onValueChange={setTuning} />
            </Field>
          )}
          <ProjectLink />
        </>
      )}
    </AskDialog>
  )
}

function CupedDialog({ experiment, onClose }: StatsDialogProps) {
  const { team } = useCurrentProject()
  const { defaults } = useExperimentDefaults(team.id)
  const { cuped = {}, ...rest } = experiment.stats_config
  const [choice, setChoice] = useState(choiceOf(cuped.enabled))
  const [days, setDays] = useState(String(cuped.lookback_days ?? defaults.lookback))
  const change = useChange(experiment)
  const lookback = wholeNumber(days, LOOKBACK)
  const save = () => {
    const { enabled: _enabled, lookback_days: _days, ...others } = cuped as Record<string, unknown>
    const next = { ...others, ...(choice !== 'default' && { enabled: choice === 'on' }), ...(choice === 'on' && lookback !== undefined && { lookback_days: lookback }) }
    change.mutate({ stats_config: { ...rest, ...(Object.keys(next).length > 0 && { cuped: next }) } }, { onSuccess: onClose })
  }
  return (
    <AskDialog
      open
      onClose={onClose}
      title="CUPED variance reduction"
      error={change.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={change.isPending}
            disabledReason={choice === 'on' && lookback === undefined ? `Enter a whole number from ${LOOKBACK.least} to ${LOOKBACK.most}` : undefined}
            onClick={save}
          >
            Save
          </Button>
        </>
      }
    >
      <RadioGroup label="CUPED for this experiment" name="cuped" options={choices(defaults.cuped)} value={choice} onChange={setChoice} />
      {choice === 'on' && (
        <Field label="Lookback window, in days" hint={`How much of the time before the start is used. From ${LOOKBACK.least} to ${LOOKBACK.most} days.`}>
          <Input type="number" min={LOOKBACK.least} max={LOOKBACK.most} step={1} value={days} onValueChange={setDays} />
        </Field>
      )}
      <Banner>It works for means, and for funnels in order. Other metrics stay as they are.</Banner>
      <ProjectLink />
    </AskDialog>
  )
}
