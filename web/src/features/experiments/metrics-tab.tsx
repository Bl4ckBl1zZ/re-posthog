import { useQuery } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { ArrowDown, ArrowDownUp, ArrowUp, ChartArea, Copy, Ellipsis, Info, Pencil, Plus, Share2, SquareStack, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useTeamId } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextArea } from '@/components/field'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { KeyPicker } from '@/components/property-filter/key-picker'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { AskDialog } from '@/features/flags/ask-dialog'

import { type Breakdown, type Experiment, type ExperimentChange, type Metric, type Role, type SharedMetric, sharedMetricsQuery, updateExperiment } from './api'
import { useChange, useChanged } from './experiment-actions'
import { ExposuresCard } from './exposures'
import { isOld, metricName } from './metric'
import { MetricDialog } from './metric-dialog'
import { isShared, moved, orderChange, otherRole, type Placed, placedMetrics, toOtherSection, withMetric, without, withShared } from './metric-lists'
import { MetricsTable } from './metrics-table'
import { SharedMetricsDialog } from './shared-metrics-dialog'
import { useSharedChange } from './shared-metric-actions'

/** The hypothesis, who saw a variant, and what came of it. */
export function MetricsTab({ experiment }: { experiment: Experiment }) {
  const [adding, setAdding] = useState<Adding | null>(null)
  const isEmpty = experiment.metrics.length + experiment.metrics_secondary.length + experiment.saved_metrics.length === 0
  return (
    <div className="flex flex-col gap-6">
      <div className="grid items-start gap-4 lg:grid-cols-2">
        <Hypothesis experiment={experiment} />
        <ExposuresCard experiment={experiment} />
      </div>
      {isEmpty ? (
        <section aria-label="Metrics" className="flex flex-col items-center gap-3 rounded-lg border border-line bg-surface px-6 py-10 text-center">
          <ChartArea size={28} aria-hidden className="text-muted" />
          <h2 className="text-base font-semibold">Add metrics to measure your experiment</h2>
          <p className="max-w-lg text-muted">
            Primary metrics represent the main goal of the experiment. Secondary metrics provide additional context and help detect unintended
            side effects. {experiment.start_date !== null && 'Metrics can be added, removed, or changed at any time.'}
          </p>
          <span className="flex flex-wrap justify-center gap-2">
            <AddMetric role="primary" label="Add primary metric" onAdd={setAdding} />
            <AddMetric role="secondary" label="Add secondary metric" onAdd={setAdding} />
          </span>
        </section>
      ) : (
        <>
          <Section role="primary" experiment={experiment} onAdd={setAdding} />
          <Section role="secondary" experiment={experiment} onAdd={setAdding} />
        </>
      )}
      {adding && <AddDialog experiment={experiment} adding={adding} onClose={() => setAdding(null)} />}
    </div>
  )
}

export interface Adding {
  role: Role
  what: 'new' | 'shared'
}

export function AddMetric({ role, label = 'Add metric', onAdd }: { role: Role; label?: string; onAdd: (adding: Adding) => void }) {
  return (
    <Menu
      align="end"
      trigger={
        <Button size="sm" icon={<Plus size={14} aria-hidden />} aria-label={`Add ${role} metric`}>
          {label}
        </Button>
      }
    >
      <MenuItem icon={<Plus size={14} aria-hidden />} onSelect={() => onAdd({ role, what: 'new' })}>
        Single-use metric
      </MenuItem>
      <MenuItem icon={<Share2 size={14} aria-hidden />} onSelect={() => onAdd({ role, what: 'shared' })}>
        Shared metric
      </MenuItem>
    </Menu>
  )
}

function AddDialog({ experiment, adding: { role, what }, onClose }: { experiment: Experiment; adding: Adding; onClose: () => void }) {
  const change = useChange(experiment)
  const save = (next: ExperimentChange) => change.mutate(next, { onSuccess: onClose })
  if (what === 'shared') {
    return (
      <SharedMetricsDialog
        taken={experiment.saved_metrics.map(({ saved_metric: id }) => id)}
        pending={change.isPending}
        error={change.error}
        onAdd={(metrics) => save(withShared(experiment, role, metrics.map(({ id }) => id)))}
        onClose={onClose}
      />
    )
  }
  return (
    <MetricDialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={`Create new ${role} metric`}
      metric={null}
      onSave={(metric) => save(withMetric(experiment, role, metric))}
      pending={change.isPending}
      error={change.error}
    />
  )
}

function Hypothesis({ experiment }: { experiment: Experiment }) {
  const [text, setText] = useState<string | null>(null)
  const change = useChange(experiment)
  const close = () => setText(null)
  return (
    <section aria-label="Hypothesis" className="rounded-lg border border-line bg-surface px-4 py-3">
      <div className="flex items-center justify-between gap-2">
        <h2 className="font-semibold">Hypothesis</h2>
        <IconButton
          size="sm"
          label="Edit hypothesis"
          icon={<Pencil size={14} aria-hidden />}
          onClick={() => {
            change.reset()
            setText(experiment.description ?? '')
          }}
        />
      </div>
      <p className={experiment.description ? 'whitespace-pre-wrap wrap-anywhere' : 'text-muted'}>
        {experiment.description || 'Add your hypothesis for this test'}
      </p>
      <Dialog open={text !== null} onOpenChange={(open) => !open && close()} title="Edit hypothesis">
        <div className="flex flex-col gap-3">
          {change.error && <Banner tone="danger">{change.error.message}</Banner>}
          <TextArea
            rows={6}
            maxLength={3000}
            aria-label="Hypothesis"
            placeholder="Add your hypothesis for this test"
            value={text ?? ''}
            onChange={(event) => setText(event.target.value)}
          />
          <DialogActions>
            <Button onClick={close}>Cancel</Button>
            <Button variant="primary" loading={change.isPending} onClick={() => change.mutate({ description: text ?? '' }, { onSuccess: close })}>
              Save
            </Button>
          </DialogActions>
        </div>
      </Dialog>
    </section>
  )
}

const TITLES = { primary: 'Primary metrics', secondary: 'Secondary metrics' }

type Asking = { what: 'edit' | 'breakdown' | 'duplicate' | 'remove'; placed: Placed }

function Section({ role, experiment, onAdd }: { role: Role; experiment: Experiment; onAdd: (adding: Adding) => void }) {
  const { team } = useCurrentProject()
  const navigate = useNavigate()
  const changed = useChanged()
  const [asking, setAsking] = useState<Asking | null>(null)
  const placed = placedMetrics(experiment, role)
  const shared = useQuery({ ...sharedMetricsQuery(team.id), enabled: placed.some(isShared) })
  const change = useMutation({
    mutationFn: (next: ExperimentChange) => updateExperiment(team.id, experiment, next),
    onSuccess: async (next) => {
      await changed(next)
      setAsking(null)
    },
  })
  const quick = (next: ExperimentChange) => change.mutate(next, { onError: (error) => toast.error('The metrics were not changed', error.message) })
  const ask = (what: Asking['what'], one: Placed) => {
    change.reset()
    setAsking({ what, placed: one })
  }
  const close = () => setAsking(null)
  const other = otherRole(role)
  const openShared = (one: Placed) => {
    if (!isShared(one)) return
    void navigate({ to: '/project/$teamId/experiments/shared-metrics/$metricId', params: { teamId: team.id, metricId: String(one.from.link.saved_metric) } })
  }
  const edit = (one: Placed) => (isShared(one) ? openShared(one) : ask('edit', one))
  const isLastPrimary = role === 'primary' && placed.length === 1
  const controls = (one: Placed, index: number) => {
    const name = metricName(one.metric)
    const breakdowns = isOld(one.metric) ? null : (one.metric.breakdownFilter?.breakdowns ?? [])
    return (
      <>
        <IconButton size="sm" label={isOld(one.metric) ? `Replace ${name}` : `Edit ${name}`} icon={<Pencil size={14} aria-hidden />} onClick={() => edit(one)} />
        <Menu align="end" trigger={<IconButton size="sm" label={`More for ${name}`} icon={<Ellipsis size={14} aria-hidden />} />}>
          {breakdowns !== null && breakdowns.length < 3 && (
            <MenuItem icon={<SquareStack size={14} aria-hidden />} onSelect={() => ask('breakdown', one)}>
              Add breakdown
            </MenuItem>
          )}
          {!isOld(one.metric) && (
            <MenuItem
              icon={<Copy size={14} aria-hidden />}
              onSelect={() => (isShared(one) ? ask('duplicate', one) : quick(withMetric(experiment, role, copyOf(one.metric as Metric))))}
            >
              Duplicate
            </MenuItem>
          )}
          <MenuItem
            icon={<ArrowDownUp size={14} aria-hidden />}
            disabledReason={isLastPrimary ? 'An experiment needs at least one primary metric' : undefined}
            onSelect={() => quick(toOtherSection(experiment, one))}
          >
            Make {other} metric
          </MenuItem>
          {index > 0 && (
            <MenuItem icon={<ArrowUp size={14} aria-hidden />} onSelect={() => quick(orderChange(role, moved(placed, index, index - 1)))}>
              Move up
            </MenuItem>
          )}
          {index < placed.length - 1 && (
            <MenuItem icon={<ArrowDown size={14} aria-hidden />} onSelect={() => quick(orderChange(role, moved(placed, index, index + 1)))}>
              Move down
            </MenuItem>
          )}
          <MenuSeparator />
          <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => ask('remove', one)}>
            {isShared(one) ? 'Remove from experiment' : 'Delete'}
          </MenuItem>
        </Menu>
      </>
    )
  }
  const definition = (one: Placed): SharedMetric | undefined =>
    isShared(one) ? shared.data?.results.find(({ id }) => id === one.from.link.saved_metric) : undefined
  const removeBreakdown = (one: Placed, at: number) => {
    if (isOld(one.metric)) return
    ask('breakdown', one)
    setAsking({ what: 'breakdown', placed: { ...one, metric: withBreakdowns(one.metric, (one.metric.breakdownFilter?.breakdowns ?? []).toSpliced(at, 1)) } })
  }
  const { what, placed: target } = asking ?? {}
  return (
    <section aria-label={TITLES[role]} className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-base font-semibold">{TITLES[role]}</h2>
        {role === 'secondary' && (
          <Tooltip content="Secondary metrics capture additional outcomes. They help you understand broader impacts and side effects beyond the primary goal.">
            <span tabIndex={0} role="img" aria-label="About secondary metrics" className="rounded-sm text-muted">
              <Info size={14} aria-hidden />
            </span>
          </Tooltip>
        )}
        {role === 'primary' && experiment.start_date !== null && placed.length > 0 && <HowToRead isFrequentist={experiment.stats_config.method === 'frequentist'} />}
        <span className="flex-1" />
        {placed.length > 0 && <AddMetric role={role} onAdd={onAdd} />}
      </div>
      {placed.length === 0 ? (
        <div className="flex flex-col items-center gap-3 rounded-lg border border-line bg-surface px-6 py-8 text-center">
          <ChartArea size={24} aria-hidden className="text-muted" />
          <p className="max-w-lg text-muted">
            {role === 'secondary'
              ? 'Secondary metrics provide additional context and help detect unintended side effects.'
              : 'Primary metrics represent the main goal of the experiment and directly measure if your hypothesis was successful.'}
          </p>
          <AddMetric role={role} onAdd={onAdd} />
        </div>
      ) : (
        <MetricsTable
          experiment={experiment}
          label={TITLES[role]}
          metrics={placed}
          controls={controls}
          onMove={(from, to) => quick(orderChange(role, moved(placed, from, to)))}
          onRemoveBreakdown={removeBreakdown}
        />
      )}
      {target && what === 'edit' && 'own' in target.from && (
        <MetricDialog
          open
          onOpenChange={(open) => !open && close()}
          title={isOld(target.metric) ? 'Replace metric' : 'Edit metric'}
          metric={target.metric}
          onSave={(metric) => 'own' in target.from && change.mutate(withMetric(experiment, role, metric, target.from.own))}
          pending={change.isPending}
          error={change.error}
        />
      )}
      {target && what === 'breakdown' && !isOld(target.metric) && (
        <BreakdownDialog
          experiment={experiment}
          placed={target}
          metric={target.metric}
          definition={definition(target)}
          onSaved={close}
          onClose={close}
        />
      )}
      {target && what === 'duplicate' && isShared(target) && (
        <AskDialog
          open
          onClose={close}
          title="Duplicate this shared metric?"
          error={change.error}
          actions={
            <>
              <Button onClick={close}>Cancel</Button>
              <Button
                onClick={() =>
                  void navigate({
                    to: '/project/$teamId/experiments/shared-metrics/new',
                    params: { teamId: team.id },
                    search: { from: target.from.link.saved_metric },
                  })
                }
              >
                Duplicate as shared metric
              </Button>
              <Button variant="primary" loading={change.isPending} onClick={() => change.mutate(withMetric(experiment, role, copyOf(target.metric as Metric)))}>
                Duplicate as single-use metric
              </Button>
            </>
          }
        >
          <p>
            <b>As a single-use metric</b> adds an editable copy to this experiment only. Other experiments using the shared metric are
            unaffected.
          </p>
          <p>
            <b>As a shared metric</b> takes you to the form to customize and save a new shared metric, ready to be added to any experiment.
          </p>
        </AskDialog>
      )}
      <ConfirmDialog
        open={what === 'remove'}
        onOpenChange={(open) => !open && close()}
        title={target && isShared(target) ? 'Remove this metric from the experiment?' : 'Delete this metric?'}
        confirmLabel={target && isShared(target) ? 'Remove from experiment' : 'Delete metric'}
        pending={change.isPending}
        error={change.error}
        onConfirm={() => target && change.mutate(without(experiment, target))}
      >
        {target && isShared(target)
          ? 'This will remove the shared metric from this experiment. The shared metric itself will not be deleted.'
          : 'This will permanently remove this metric from the experiment. This action cannot be undone.'}
      </ConfirmDialog>
    </section>
  )
}

/** The server gives it an id of its own. */
function copyOf({ uuid: _uuid, ...metric }: Metric): Metric {
  return { ...metric, name: `${metricName(metric as Metric)} (copy)` } as Metric
}

export function withBreakdowns(metric: Metric, breakdowns: Breakdown[]): Metric {
  const { breakdownFilter: before, ...rest } = metric
  return (breakdowns.length === 0 ? rest : { ...rest, breakdownFilter: { ...before, breakdowns } }) as Metric
}

interface BreakdownDialogProps {
  experiment: Experiment
  placed: Placed
  metric: Metric
  /** Of a shared metric, which is changed for all experiments. */
  definition: SharedMetric | undefined
  onSaved: () => void
  onClose: () => void
}

/** Results for parts of the people. */
function BreakdownDialog({ experiment, placed, metric, definition, onSaved, onClose }: BreakdownDialogProps) {
  const teamId = useTeamId()
  const [breakdowns, setBreakdowns] = useState(metric.breakdownFilter?.breakdowns ?? [])
  const own = useChange(experiment)
  const common = useSharedChange(definition?.id ?? null)
  const error = own.error ?? common.error
  const save = () => {
    const next = withBreakdowns(metric, breakdowns)
    if ('own' in placed.from) own.mutate(withMetric(experiment, placed.role, next, placed.from.own), { onSuccess: onSaved })
    else if (definition) {
      const { name: _name, ...query } = next
      common.mutate({ query: query as Metric }, { onSuccess: onSaved })
    }
  }
  const add = (breakdown: Breakdown) => setBreakdowns([...breakdowns, breakdown])
  return (
    <AskDialog
      open
      onClose={onClose}
      title={`Breakdowns of ${metricName(metric)}`}
      error={error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={own.isPending || common.isPending}
            disabledReason={isShared(placed) && !definition ? 'The shared metric is still loading' : undefined}
            onClick={save}
          >
            Save
          </Button>
        </>
      }
    >
      <p>Results are also shown for each value of a property, as it was when people saw their variant. Up to 3.</p>
      {isShared(placed) && (
        <Banner tone="warning">
          This is a shared metric. The change applies to all {definition?.linked_experiments.length ?? ''} experiments that use it.
        </Banner>
      )}
      {breakdowns.length > 0 && (
        <ul className="flex flex-col gap-1">
          {breakdowns.map(({ property }, index) => (
            <li key={`${property} ${index}`} className="flex items-center gap-2">
              <span className="font-mono text-xs">{property}</span>
              <IconButton size="sm" label={`Remove ${property}`} icon={<Trash2 size={14} aria-hidden />} onClick={() => setBreakdowns(breakdowns.toSpliced(index, 1))} />
            </li>
          ))}
        </ul>
      )}
      {breakdowns.length < 3 && (
        <KeyPicker
          key={breakdowns.length}
          teamId={teamId}
          types={['event', 'person', 'group']}
          label="Property to break down by"
          placeholder="Such as the browser or the country"
          filter={null}
          onPick={(filter) => {
            if (filter.type === 'event' || filter.type === 'person') add({ type: filter.type, property: filter.key })
            if (filter.type === 'group') add({ type: 'group', property: filter.key, group_type_index: filter.group_type_index })
          }}
        />
      )}
    </AskDialog>
  )
}

function HowToRead({ isFrequentist }: { isFrequentist: boolean }) {
  return (
    <Tooltip
      content={
        <span className="flex flex-col gap-1">
          <span className="font-medium">Is my variant significant?</span>
          <span>Look at the column “Delta”. Green with an arrow: the variant won. Red with an arrow: it lost. No color: not statistically significant.</span>
          <span>
            The bars show {isFrequentist ? 'confidence' : 'credible'} intervals. When one does not cross the 0% line, the result is significant.
          </span>
        </span>
      }
    >
      <span tabIndex={0} className="rounded-sm text-xs text-accent">
        How to read
      </span>
    </Tooltip>
  )
}
