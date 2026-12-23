import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Plus, Settings2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { formatDateTime } from '@/lib/format'

import {
  type Action,
  actOn,
  deleteExperiment,
  type Experiment,
  type ExperimentChange,
  experimentQuery,
  healthQuery,
  keys,
  type AnyMetric,
  type Role,
  sharedMetricsQuery,
  updateExperiment,
  variantsOf,
} from './api'
import { ExposuresPanel } from './exposures'
import { Findings } from './findings'
import { Lifecycle } from './lifecycle'
import { isOld, metricName } from './metric'
import { MetricDialog } from './metric-dialog'
import { MetricCard } from './metric-results'
import { PlanningPanel } from './planning'
import { SettingsDialog } from './settings-dialog'
import { conclusionLabel, StatusBadge } from './status'

const route = getRouteApi('/signed-in/project/$teamId/experiments/$experimentId')

const DONE: Record<Action['action'], string> = {
  launch: 'Experiment launched',
  pause: 'Experiment paused',
  resume: 'Experiment resumed',
  freeze_exposure: 'Nobody new comes in',
  unfreeze_exposure: 'New people come in again',
  end: 'Experiment ended',
  ship_variant: 'Variant shipped',
  archive: 'Experiment archived',
  unarchive: 'Experiment is back',
  reset: 'Experiment is a draft again',
  duplicate: 'Copy created',
}

export function ExperimentPage() {
  const { team } = useCurrentProject()
  const id = Number(route.useParams().experimentId)
  const experiment = useQuery(experimentQuery(team.id, id))
  if (experiment.data) return <Detail key={id} experiment={experiment.data} />
  if (experiment.error) {
    return <ErrorState isPage title="This experiment could not be loaded" error={experiment.error} onRetry={() => void experiment.refetch()} />
  }
  return <LoadingState />
}

const FIELD = { primary: 'metrics', secondary: 'metrics_secondary' } as const

function Detail({ experiment }: { experiment: Experiment }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [settings, setSettings] = useState(false)
  const health = useQuery(healthQuery(team.id, experiment))
  const changed = async (next: Experiment) => {
    client.setQueryData(experimentQuery(team.id, next.id).queryKey, next)
    await client.invalidateQueries({ queryKey: keys.all(team.id) })
  }
  const act = useMutation({
    mutationFn: (action: Action) => actOn(team.id, experiment.id, action),
    onSuccess: async (next, { action }) => {
      await changed(next)
      toast.success(DONE[action])
    },
  })
  const update = useMutation({
    mutationFn: (change: ExperimentChange) => updateExperiment(team.id, experiment, change),
    onSuccess: async (next) => {
      await changed(next)
      setSettings(false)
      toast.success('Experiment saved')
    },
  })
  const remove = useMutation({
    mutationFn: () => deleteExperiment(team.id, experiment.id),
    onSuccess: () => client.invalidateQueries({ queryKey: [...keys.all(team.id), 'list'] }),
  })
  const { start_date: start, end_date: end, conclusion, conclusion_comment: comment, holdout } = experiment
  const time = (value: string) => formatDateTime(value, team.timezone)
  return (
    <>
      <PageHeader
        title={experiment.name}
        description={experiment.description}
        back={
          <Link to="/project/$teamId/experiments" params={{ teamId: team.id }} className="hover:underline">
            Experiments
          </Link>
        }
        actions={
          <>
            <Button
              icon={<Settings2 size={14} aria-hidden />}
              onClick={() => {
                update.reset()
                setSettings(true)
              }}
            >
              Settings
            </Button>
            <Lifecycle experiment={experiment} act={act} remove={remove} />
          </>
        }
      />
      <div className="flex flex-col gap-5">
        <Panel>
          <dl className="flex flex-wrap gap-x-10 gap-y-3">
            <Fact label="Status">
              <StatusBadge experiment={experiment} />
            </Fact>
            <Fact label="Feature flag">
              <span className="font-mono text-xs">{experiment.feature_flag_key}</span>
            </Fact>
            <Fact label="Variants">
              {variantsOf(experiment).map(({ key, rollout_percentage: share }) => `${key} ${share}%`).join(', ')}
            </Fact>
            {start && <Fact label="Started">{time(start)}</Fact>}
            {end && <Fact label="Ended">{time(end)}</Fact>}
            {holdout && <Fact label="Holdout">{holdout.name}</Fact>}
            {conclusion && <Fact label="Conclusion">{conclusionLabel(conclusion)}</Fact>}
          </dl>
          {comment && <p className="mt-3 max-w-2xl whitespace-pre-wrap">{comment}</p>}
        </Panel>
        {experiment.status === 'paused' && (
          <Banner tone="warning">The flag is disabled, so nobody gets a variant until you resume.</Banner>
        )}
        {experiment.status === 'exposure_frozen' && <Banner>Nobody new gets a variant. Those who have one keep it, and still count.</Banner>}
        {/* The banner above says that a paused one has a disabled flag. */}
        <Findings findings={(health.data?.findings ?? []).filter(({ code }) => experiment.status !== 'paused' || code !== 'flag_off_while_running')} />
        {start !== null && <ExposuresPanel experiment={experiment} />}
        {end === null && <PlanningPanel experiment={experiment} />}
        <Metrics role="primary" title="Goal metrics" experiment={experiment} onChanged={changed} />
        <Metrics role="secondary" title="Secondary metrics" experiment={experiment} onChanged={changed} />
      </div>
      <SettingsDialog
        open={settings}
        onOpenChange={setSettings}
        experiment={experiment}
        onSave={update.mutate}
        pending={update.isPending}
        error={update.error}
      />
    </>
  )
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="min-w-0">
      <dt className="text-xs text-muted">{label}</dt>
      <dd className="wrap-anywhere">{children}</dd>
    </div>
  )
}

interface MetricsProps {
  role: Role
  title: string
  experiment: Experiment
  onChanged: (experiment: Experiment) => Promise<void>
}

type Removing = { kind: 'own'; index: number; name: string } | { kind: 'shared'; id: number; name: string }

function Metrics({ role, title, experiment, onChanged }: MetricsProps) {
  const { team } = useCurrentProject()
  const [editing, setEditing] = useState<number | 'new' | null>(null)
  const [removing, setRemoving] = useState<Removing | null>(null)
  const shared = useQuery(sharedMetricsQuery(team.id))
  const own = experiment[FIELD[role]]
  const links = experiment.saved_metrics.filter(({ metadata }) => metadata.type === role)
  const save = useMutation({
    mutationFn: (change: ExperimentChange) => updateExperiment(team.id, experiment, change),
    onSuccess: async (next) => {
      await onChanged(next)
      setEditing(null)
      setRemoving(null)
    },
  })
  const setOwn = (metrics: AnyMetric[]) => save.mutate(role === 'primary' ? { metrics } : { metrics_secondary: metrics })
  const setLinks = (next: { id: number; role: Role }[]) =>
    save.mutate({ saved_metrics_ids: next.map(({ id, role: type }) => ({ id, metadata: { type } })) })
  const linked = experiment.saved_metrics.map(({ saved_metric: id, metadata }) => ({ id, role: metadata.type }))
  const free = (shared.data?.results ?? []).filter(({ id }) => !linked.some((link) => link.id === id))
  const open = (next: number | 'new') => {
    save.reset()
    setEditing(next)
  }
  const edited = typeof editing === 'number' ? (own[editing] ?? null) : null
  const isEmpty = own.length + links.length === 0
  return (
    <section aria-label={title} className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="flex-1 text-base font-semibold">{title}</h2>
        <Menu
          align="end"
          trigger={
            <Button size="sm" icon={<Plus size={14} aria-hidden />} aria-label={`Add to ${title.toLowerCase()}`}>
              Add metric
            </Button>
          }
        >
          <MenuItem onSelect={() => open('new')}>New metric</MenuItem>
          {free.length > 0 && <MenuSeparator />}
          {free.map(({ id, name }) => (
            <MenuItem key={id} onSelect={() => setLinks([...linked, { id, role }])}>
              {name}
            </MenuItem>
          ))}
        </Menu>
      </div>
      {save.error && editing === null && removing === null && <Banner tone="danger">{save.error.message}</Banner>}
      {isEmpty && (
        <p className="rounded-lg border border-line bg-surface p-4 text-muted">
          {role === 'primary' ? 'What should get better? Add a metric for it.' : 'What should not get worse? Watch it with a metric here.'}
        </p>
      )}
      {own.map((metric, index) => (
        <MetricCard
          key={metric.uuid ?? index}
          experiment={experiment}
          metric={metric}
          shared={false}
          onEdit={() => open(index)}
          onRemove={() => setRemoving({ kind: 'own', index, name: metricName(metric) })}
        />
      ))}
      {links.map(({ id, saved_metric: metric, name, query }) => (
        <MetricCard
          key={id}
          experiment={experiment}
          metric={{ ...query, name }}
          shared
          onEdit={() => undefined}
          onRemove={() => setRemoving({ kind: 'shared', id: metric, name })}
        />
      ))}
      <MetricDialog
        open={editing !== null}
        onOpenChange={(next) => !next && setEditing(null)}
        title={edited === null ? 'New metric' : isOld(edited) ? 'Replace metric' : 'Edit metric'}
        metric={edited}
        onSave={(metric) => setOwn(typeof editing === 'number' ? own.with(editing, metric) : [...own, metric])}
        pending={save.isPending}
        error={save.error}
      />
      <ConfirmDialog
        open={removing !== null}
        onOpenChange={(next) => !next && setRemoving(null)}
        title={`Remove ${removing?.name ?? 'metric'}?`}
        confirmLabel="Remove metric"
        pending={save.isPending}
        error={save.error}
        onConfirm={() => {
          if (removing?.kind === 'own') setOwn(own.toSpliced(removing.index, 1))
          if (removing?.kind === 'shared') setLinks(linked.filter(({ id }) => id !== removing.id))
        }}
      >
        {removing?.kind === 'shared' ? 'The shared metric itself stays.' : 'Its definition is lost. The events stay, so you can add it again.'}
      </ConfirmDialog>
    </section>
  )
}
