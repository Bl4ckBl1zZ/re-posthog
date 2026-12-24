import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import {
  Archive,
  ArchiveRestore,
  ClipboardList,
  Copy,
  Eye,
  LayoutDashboard,
  Lock,
  LockOpen,
  Pause,
  Play,
  RotateCcw,
  Trash2,
  UsersRound,
} from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Field } from '@/components/field'
import type { MenuItem } from '@/components/menu'
import { Select } from '@/components/select'
import { Checkbox } from '@/components/switch'
import { toast } from '@/components/toast'
import { createCohort } from '@/features/cohorts/api'
import { createDashboard } from '@/features/dashboards/api'
import { AskDialog } from '@/features/flags/ask-dialog'
import { useOtherProjects } from '@/features/flags/bulk'
import { Cards } from '@/features/flags/cards'
import { surveyOfFlag } from '@/features/flags/links'
import { createInsight } from '@/features/insights/api'

import {
  type Action,
  actOn,
  deleteExperiment,
  type Experiment,
  type ExperimentChange,
  experimentQuery,
  keys,
  shippedVariant,
  updateExperiment,
  variantsOf,
} from './api'
import { ConclusionFields, type Outcome } from './conclusion'
import { CopyDialog } from './copy-dialog'
import { exposureCohort, insightOf } from './links'
import { isOld } from './metric'

/** Keeps what the server answered, and brings the lists up to date. */
export function useChanged() {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  return async (next: Experiment) => {
    client.setQueryData(experimentQuery(team.id, next.id).queryKey, next)
    await Promise.all([
      client.invalidateQueries({ queryKey: keys.all(team.id) }),
      // It turns the flag on and off, and changes who gets what.
      client.invalidateQueries({ queryKey: ['flags', team.id] }),
    ])
  }
}

/** Saves a part of an experiment. If somebody else changed it too, the server puts both together where it can. */
export function useChange(experiment: Experiment) {
  const { team } = useCurrentProject()
  const changed = useChanged()
  return useMutation({
    mutationFn: (change: ExperimentChange) => updateExperiment(team.id, experiment, change),
    onSuccess: changed,
  })
}

/** An entry whose name is text, as the panel of the page shows it too. */
type Entry = MenuItem & { label: string }

const DONE: Record<Action['action'], string> = {
  launch: 'Experiment launched',
  pause: 'Experiment paused',
  resume: 'Experiment resumed',
  freeze_exposure: 'Exposure frozen',
  unfreeze_exposure: 'Exposure unfrozen',
  end: 'Experiment ended',
  ship_variant: 'Experiment ended, and the variant is rolled out',
  archive: 'Experiment archived',
  unarchive: 'Experiment unarchived',
  reset: 'Analysis reset',
  duplicate: 'Experiment duplicated',
  copy_to_project: 'Experiment copied',
}

type Question = 'pause' | 'resume' | 'freeze' | 'unfreeze' | 'reset' | 'archive' | 'delete' | 'end' | 'conclusion' | 'duplicate' | 'copy'

export const isLive = ({ status }: Experiment) => status !== 'draft' && status !== 'stopped'

/**
 * What can be done with an experiment, for the menu of a row, and for the menu and the panel of its page. `dialogs`
 * must be on the page once.
 */
export function useExperimentActions({ onDeleted }: { onDeleted?: () => void } = {}) {
  const { team } = useCurrentProject()
  const { others } = useOtherProjects()
  const client = useQueryClient()
  const navigate = useNavigate()
  const changed = useChanged()
  const [asking, setAsking] = useState<{ what: Question; experiment: Experiment } | null>(null)
  const act = useMutation({
    mutationFn: ({ id, action }: { id: number; action: Action }) => actOn(team.id, id, action),
    onSuccess: async (next, { action }) => {
      await changed(next)
      toast.success(DONE[action.action])
      setAsking(null)
    },
  })
  const refresh = () => client.invalidateQueries({ queryKey: keys.all(team.id) })
  const remove = useMutation({
    mutationFn: ({ id }: Experiment) => deleteExperiment(team.id, id),
    onSuccess: (_, { id, name }) => {
      setAsking(null)
      onDeleted?.()
      // Not the page of the one that is gone, which would show an error until it is left.
      client.removeQueries({ queryKey: experimentQuery(team.id, id).queryKey })
      void refresh()
      toast.undo(`${name} deleted`, async () => {
        await deleteExperiment(team.id, id, false)
        await refresh()
      })
    },
  })
  const failed = (title: string) => (error: Error) => toast.error(title, error.message)
  const cohort = useMutation({
    mutationFn: (experiment: Experiment) => createCohort(team.id, exposureCohort(experiment)),
    onSuccess: async ({ id }) => {
      await client.invalidateQueries({ queryKey: ['cohorts', team.id] })
      toast.success('Exposure cohort created')
      await navigate({ to: '/project/$teamId/cohorts/$cohortId', params: { teamId: team.id, cohortId: String(id) }, search: {} })
    },
    onError: failed('The cohort could not be created'),
  })
  const dashboard = useMutation({
    mutationFn: async (experiment: Experiment) => {
      const metrics = [...experiment.metrics, ...experiment.metrics_secondary, ...experiment.saved_metrics.map(({ query, name }) => ({ ...query, name }))]
      const insights = metrics.flatMap((metric) => (isOld(metric) ? [] : (insightOf(experiment, metric) ?? [])))
      const made = await createDashboard(team.id, { name: `Experiment: ${experiment.name}`, description: `Metrics of the experiment ${experiment.name}, by variant.` })
      // One after the other, so that they stand in the order of the experiment.
      for (const insight of insights) await createInsight(team.id, { ...insight, dashboards: [made.id] })
      return made
    },
    onSuccess: async ({ id }) => {
      await client.invalidateQueries({ queryKey: ['dashboards', team.id] })
      toast.success('Dashboard created')
      await navigate({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId: team.id, dashboardId: id }, search: {} })
    },
    onError: failed('The dashboard could not be created'),
  })
  const ask = (what: Question, experiment: Experiment) => {
    act.reset()
    remove.reset()
    setAsking({ what, experiment })
  }
  const run = (experiment: Experiment, action: Action) => act.mutate({ id: experiment.id, action })
  const quick = (experiment: Experiment, action: Action) =>
    act.mutate({ id: experiment.id, action }, { onError: failed('That did not work') })

  /** Three groups: what it makes, what changes how it runs, and how it goes away. */
  const sections = (experiment: Experiment): Entry[][] => {
    const isLaunched = experiment.status !== 'draft'
    const isPaused = experiment.status === 'paused'
    const isFrozen = experiment.status === 'exposure_frozen'
    const runs = isLive(experiment)
    const old = [...experiment.metrics, ...experiment.metrics_secondary].some(isOld)
    const entries: (Entry | false)[][] = [
      [
        { label: 'Duplicate', icon: <Copy size={14} aria-hidden />, onSelect: () => ask('duplicate', experiment) },
        others.length > 0 && {
          label: 'Copy to project',
          icon: <Copy size={14} aria-hidden />,
          disabledReason: old ? 'Not possible with metrics of an older version.' : undefined,
          onSelect: () => ask('copy', experiment),
        },
        isLaunched && {
          label: 'Create exposure cohort',
          icon: <UsersRound size={14} aria-hidden />,
          disabledReason: cohort.isPending ? 'Creating the cohort…' : undefined,
          onSelect: () => cohort.mutate(experiment),
        },
        isLaunched && {
          label: 'Create dashboard',
          icon: <LayoutDashboard size={14} aria-hidden />,
          disabledReason: dashboard.isPending ? 'Creating the dashboard…' : undefined,
          onSelect: () => dashboard.mutate(experiment),
        },
        isLaunched && {
          label: 'Create survey',
          icon: <ClipboardList size={14} aria-hidden />,
          href: surveyOfFlag(team.id, experiment.feature_flag.id),
        },
      ],
      [
        isPaused && { label: 'Resume experiment', icon: <Play size={14} aria-hidden />, onSelect: () => ask('resume', experiment) },
        experiment.can_freeze_exposure && {
          label: 'Freeze exposure',
          icon: <Lock size={14} aria-hidden />,
          onSelect: () => ask('freeze', experiment),
        },
        isFrozen && { label: 'Unfreeze exposure', icon: <LockOpen size={14} aria-hidden />, onSelect: () => ask('unfreeze', experiment) },
        runs &&
          !isPaused && { label: 'Pause experiment', danger: true, icon: <Pause size={14} aria-hidden />, onSelect: () => ask('pause', experiment) },
        isLaunched && { label: 'Reset analysis', danger: true, icon: <RotateCcw size={14} aria-hidden />, onSelect: () => ask('reset', experiment) },
      ],
      [
        experiment.status === 'stopped' &&
          !experiment.archived && { label: 'Archive experiment', icon: <Archive size={14} aria-hidden />, onSelect: () => ask('archive', experiment) },
        experiment.archived && {
          label: 'Unarchive experiment',
          icon: <ArchiveRestore size={14} aria-hidden />,
          onSelect: () => quick(experiment, { action: 'unarchive' }),
        },
        { label: 'Delete experiment', danger: true, icon: <Trash2 size={14} aria-hidden />, onSelect: () => ask('delete', experiment) },
      ],
    ]
    return entries.map((group) => group.filter((entry) => entry !== false)).filter((group) => group.length > 0)
  }

  /** All groups as one list with lines between them. */
  const menu = (experiment: Experiment): MenuItem[] =>
    sections(experiment).flatMap((group) => group.map((entry, index) => (index === 0 ? { ...entry, separator: true } : entry)))

  /** For a row: less than on the page, where people see what it does. */
  const rowMenu = (experiment: Experiment): MenuItem[] => {
    const wanted = ['Duplicate', 'Copy to project', 'Archive experiment', 'Unarchive experiment', 'Delete experiment']
    const all = sections(experiment).flat()
    const [copies, ends] = [wanted.slice(0, 2), wanted.slice(2, 4)].map((names) => all.filter(({ label }) => names.includes(label)))
    return [
      {
        label: 'View',
        icon: <Eye size={14} aria-hidden />,
        link: { to: '/project/$teamId/experiments/$experimentId', params: { teamId: team.id, experimentId: String(experiment.id) }, search: {} },
      },
      ...(copies ?? []),
      { label: 'Create survey', icon: <ClipboardList size={14} aria-hidden />, href: surveyOfFlag(team.id, experiment.feature_flag.id) },
      ...(ends ?? []),
      ...all.filter(({ label }) => label === 'Delete experiment').map((entry) => ({ ...entry, separator: true })),
    ]
  }

  const { what, experiment } = asking ?? {}
  const close = () => setAsking(null)
  const cancel = (
    <Button disabled={act.isPending} onClick={close}>
      Cancel
    </Button>
  )
  const question = (title: string, label: string, action: Action, children: ReactNode, danger = false) =>
    experiment && (
      <AskDialog
        open
        onClose={() => !act.isPending && close()}
        title={title}
        error={act.error}
        actions={
          <>
            {cancel}
            <Button variant={danger ? 'danger' : 'primary'} loading={act.isPending} onClick={() => run(experiment, action)}>
              {label}
            </Button>
          </>
        }
      >
        {children}
      </AskDialog>
    )
  const dialogs = experiment && (
    <>
      {what === 'pause' &&
        question(
          'Pause experiment',
          'Pause experiment',
          { action: 'pause' },
          <>
            <p>
              Pausing the experiment will <b>disable the feature flag</b>, preventing any users from seeing the experiment variants. This
              is useful when you need to quickly stop exposing users to the experiment.
            </p>
            <p>The experiment can be resumed at any time. All collected data will be preserved.</p>
          </>,
          true,
        )}
      {what === 'resume' &&
        question(
          'Resume experiment',
          'Resume experiment',
          { action: 'resume' },
          <>
            <p>
              Resuming the experiment will <b>enable the feature flag</b>, allowing users to see the experiment variants again. This will
              continue the experiment from where it was paused.
            </p>
            <p>All previously collected data is preserved and new events will be tracked.</p>
          </>,
        )}
      {what === 'freeze' &&
        question(
          'Freeze exposure?',
          'Freeze exposure',
          { action: 'freeze_exposure' },
          <>
            <p>
              New users can <b>no longer enroll</b>. Everyone already enrolled keeps their variant, and metrics keep updating. Use it to
              measure the long-term impact after you stop adding new users.
            </p>
            <p>
              The people who were exposed so far go into a static cohort, and the feature flag is narrowed to it. The experiment{' '}
              <b>keeps running</b>.
            </p>
            <p>You can end the experiment, ship a variant or unfreeze it at any time. With many users this takes a while, so keep this dialog open.</p>
          </>,
        )}
      {what === 'unfreeze' &&
        question(
          'Unfreeze exposure?',
          'Unfreeze exposure',
          { action: 'unfreeze_exposure' },
          <>
            <p>
              New users can <b>enroll again</b> under the original release conditions of the flag. Everyone already enrolled keeps their
              variant, and the cohort is removed.
            </p>
            <p>People from before the freeze and from after it joined at different times, which can bias your results.</p>
          </>,
        )}
      {what === 'reset' &&
        question(
          'Reset analysis?',
          'Confirm',
          { action: 'reset' },
          <>
            <p>The experiment start and end dates will be reset and the experiment will go back to draft mode.</p>
            <p>
              All events collected thus far will still exist, but do not count for the experiment unless you move the start date back after
              launching it again.
            </p>
            <p>
              {experiment.status === 'exposure_frozen' ? (
                <>
                  The <b>exposure freeze is removed</b>: the flag serves its original release conditions again.
                </>
              ) : (
                <>
                  The <b>feature flag remains untouched</b>, so variants stay visible to users.
                </>
              )}
            </p>
            {experiment.archived && <p>Resetting will also unarchive the experiment.</p>}
          </>,
        )}
      {what === 'archive' && (
        <ArchiveDialog experiment={experiment} onClose={close} pending={act.isPending} error={act.error} onRun={(action) => run(experiment, action)} />
      )}
      {what === 'end' && (
        <EndDialog experiment={experiment} onClose={close} pending={act.isPending} error={act.error} onRun={(action) => run(experiment, action)} />
      )}
      {what === 'conclusion' && <ConclusionDialog experiment={experiment} onClose={close} />}
      {(what === 'duplicate' || what === 'copy') && <CopyDialog experiment={experiment} elsewhere={what === 'copy'} onClose={close} />}
      <ConfirmDialog
        open={what === 'delete'}
        onOpenChange={(open) => !open && close()}
        title="Delete this experiment?"
        confirmLabel="Delete"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => remove.mutate(experiment)}
      >
        The experiment with its settings will be deleted, but event data will be preserved.
        {isLive(experiment) && ' Its feature flag stays, and keeps giving people their variants.'}
      </ConfirmDialog>
    </>
  )
  return { ask, launch: (one: Experiment) => quick(one, { action: 'launch' }), isPending: act.isPending, sections, menu, rowMenu, dialogs }
}

interface ActionDialogProps {
  experiment: Experiment
  onClose: () => void
  onRun: (action: Action) => void
  pending: boolean
  error: Error | null
}

function ArchiveDialog({ experiment, onClose, onRun, pending, error }: ActionDialogProps) {
  const [disable, setDisable] = useState(false)
  return (
    <AskDialog
      open
      onClose={onClose}
      title="Archive this experiment?"
      error={error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={pending} onClick={() => onRun({ action: 'archive', body: { disable_feature_flag: disable } })}>
            Archive
          </Button>
        </>
      }
    >
      <p>This action will hide the experiment from the list by default. It can be restored at any time.</p>
      {experiment.feature_flag.active && (
        <Checkbox
          label={`Also disable and archive the linked feature flag ${experiment.feature_flag.key}`}
          hint="It is still enabled. If your code still asks for it, users fall back to the default, so remove it from your code first."
          checked={disable}
          onChange={setDisable}
        />
      )}
    </AskDialog>
  )
}

const NONE = '\0'

function EndDialog({ experiment, onClose, onRun, pending, error }: ActionDialogProps) {
  const [variant, setVariant] = useState(NONE)
  const [scope, setScope] = useState<'population' | 'everyone'>('population')
  const [outcome, setOutcome] = useState<Outcome>({ conclusion: experiment.conclusion, comment: experiment.conclusion_comment ?? '' })
  const who = experiment.feature_flag.filters.aggregation_group_type_index == null ? 'users' : 'groups'
  const shipped = shippedVariant(experiment)
  const end = () => {
    const body = { conclusion: outcome.conclusion, conclusion_comment: outcome.comment }
    onRun(
      variant === NONE || shipped !== undefined
        ? { action: 'end', body }
        : { action: 'ship_variant', body: { ...body, variant_key: variant, release_to_everyone: scope === 'everyone' } },
    )
  }
  return (
    <AskDialog
      open
      onClose={onClose}
      title="End experiment"
      error={error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={pending} disabledReason={outcome.conclusion === null ? 'Select a conclusion' : undefined} onClick={end}>
            End experiment
          </Button>
        </>
      }
    >
      {shipped !== undefined ? (
        <Banner>
          <b>{shipped}</b> is already rolled out to 100% of {who}. Ending this experiment will mark it as complete without changing the
          feature flag.
        </Banner>
      ) : (
        <>
          {experiment.status === 'exposure_frozen' && (
            <Banner>
              Exposure is frozen for this experiment. If you end it without shipping a variant, the feature flag keeps serving variants only
              to the people who were enrolled. Shipping a variant removes the freeze.
            </Banner>
          )}
          <Field label="Variant to keep (optional)" hint="Leave blank to end the experiment without rolling out a variant.">
            <Select
              options={[{ value: NONE, label: 'No variant' }, ...variantsOf(experiment).map(({ key }) => ({ value: key, label: key }))]}
              value={variant}
              onChange={setVariant}
            />
          </Field>
          {variant !== NONE && (
            <Cards
              label="How to release this variant"
              options={[
                {
                  value: 'population',
                  label: 'Roll out to the experiment population (recommended)',
                  description: `Only ${who} already in the experiment see the variant. Overrides of the flag still apply.`,
                  icon: <UsersRound size={16} aria-hidden />,
                },
                {
                  value: 'everyone',
                  label: `Roll out to all ${who}`,
                  description: `All ${who} see the variant, including those outside the experiment. Overrides are bypassed.`,
                  icon: <LockOpen size={16} aria-hidden />,
                },
              ]}
              value={scope}
              onChange={setScope}
            />
          )}
        </>
      )}
      <ConclusionFields value={outcome} onChange={setOutcome} />
    </AskDialog>
  )
}

function ConclusionDialog({ experiment, onClose }: { experiment: Experiment; onClose: () => void }) {
  const [outcome, setOutcome] = useState<Outcome>({ conclusion: experiment.conclusion, comment: experiment.conclusion_comment ?? '' })
  const change = useChange(experiment)
  const save = () =>
    change.mutate(
      { conclusion: outcome.conclusion, conclusion_comment: outcome.comment },
      {
        onSuccess: () => {
          toast.success('Conclusion saved')
          onClose()
        },
      },
    )
  return (
    <AskDialog
      open
      onClose={onClose}
      title="Edit conclusion"
      error={change.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={change.isPending} disabledReason={outcome.conclusion === null ? 'Select a conclusion' : undefined} onClick={save}>
            Save
          </Button>
        </>
      }
    >
      <ConclusionFields value={outcome} onChange={setOutcome} />
    </AskDialog>
  )
}
