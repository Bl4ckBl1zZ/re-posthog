import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router'
import { ArrowLeft, Scale, Trash2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Field, Input, TextArea } from '@/components/field'
import { Panel } from '@/components/page'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { TagEditor } from '@/components/tag-editor'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { AskDialog } from '@/features/flags/ask-dialog'
import { plural } from '@/lib/format'

import { type Metric, type SharedMetric, sharedMetricQuery } from './api'
import { afterEdit, isOld, metricProblem, newMetric, remake } from './metric'
import { MetricEditor } from './metric-dialog'
import { DeleteSharedMetric, ExperimentLinks, useSharedChange } from './shared-metric-actions'

const newRoute = getRouteApi('/signed-in/project/$teamId/experiments/shared-metrics/new')
const oneRoute = getRouteApi('/signed-in/project/$teamId/experiments/shared-metrics/$metricId')

const back = (teamId: number) => (
  <Link
    to="/project/$teamId/experiments"
    params={{ teamId }}
    search={{ tab: 'shared-metrics' }}
    className="inline-flex items-center gap-1 rounded-sm text-muted hover:text-text"
  >
    <ArrowLeft size={14} aria-hidden />
    Experiments / shared metrics
  </Link>
)

export function NewSharedMetricPage() {
  const teamId = useTeamId()
  const { from } = newRoute.useSearch()
  const source = useQuery({ ...sharedMetricQuery(teamId, from ?? 0), enabled: from !== undefined })
  if (source.error) return <ErrorState isPage title="The metric could not be loaded" error={source.error} onRetry={() => void source.refetch()} />
  if (from !== undefined && !source.data) return <LoadingState />
  return <NewMetric key={from} source={source.data} />
}

function NewMetric({ source }: { source: SharedMetric | undefined }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const create = useSharedChange(null)
  const [name, setName] = useState(source ? `${source.name} (duplicate)` : '')
  const [description, setDescription] = useState(source?.description ?? '')
  const [tags, setTags] = useState(source?.tags ?? [])
  const [metric, setMetric] = useState<Metric>(() => {
    if (!source) return newMetric('funnel')
    if (isOld(source.query)) return remake(source.query)
    // It is another metric, which sorts and counts by itself.
    const { uuid: _uuid, ...rest } = source.query
    return rest
  })
  const problem = name.trim() === '' ? 'You must give your metric a name' : (metricProblem(metric) ?? undefined)
  const save = () =>
    create.mutate(
      { name: name.trim(), description, tags, query: withoutName(metric) },
      {
        onSuccess: ({ id }) => {
          toast.success('Shared metric created')
          void navigate({ to: '/project/$teamId/experiments/shared-metrics/$metricId', params: { teamId, metricId: String(id) }, ignoreBlocker: true })
        },
      },
    )
  const button = <SaveButton pending={create.isPending} problem={problem} onClick={save} />
  return (
    <>
      <SceneHeader name="New shared metric" icon={<Scale size={16} />} back={back(teamId)} actions={button} />
      <Layout>
        {create.error && <Banner tone="danger">{create.error.message}</Banner>}
        <Field label="Name">
          <Input required value={name} onValueChange={setName} />
        </Field>
        <Field label="Description">
          <TextArea rows={2} value={description} onChange={(event) => setDescription(event.target.value)} />
        </Field>
        <div className="flex flex-col gap-1">
          <span className="font-medium">Tags</span>
          <TagEditor
            tags={tags}
            onChange={(next) => {
              setTags(next)
              return Promise.resolve()
            }}
          />
        </div>
        <MetricEditor metric={metric} onChange={setMetric} />
      </Layout>
      {button}
      <UnsavedGuard when={!create.isSuccess && !create.isPending && (name !== '' || description !== '') && source === undefined} />
    </>
  )
}

/** The name stands beside the metric, not in it. */
const withoutName = ({ name: _name, ...rest }: Metric) => rest as Metric

export function SharedMetricPage() {
  const teamId = useTeamId()
  const id = Number(oneRoute.useParams().metricId)
  const metric = useQuery(sharedMetricQuery(teamId, id))
  if (metric.data) return <OneMetric key={id} metric={metric.data} />
  if (metric.error) return <ErrorState isPage title="This metric could not be loaded" error={metric.error} onRetry={() => void metric.refetch()} />
  return <LoadingState />
}

function OneMetric({ metric: saved }: { metric: SharedMetric }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const change = useSharedChange(saved.id)
  const detail = useSharedChange(saved.id)
  const start = isOld(saved.query) ? remake(saved.query) : saved.query
  const [edited, setEdited] = useState<Metric | null>(null)
  const [asks, setAsks] = useState(false)
  const [isDeleting, setDeleting] = useState(false)
  const metric = edited ?? start
  const isDirty = edited !== null && JSON.stringify(edited) !== JSON.stringify(start)
  const running = saved.linked_experiments.filter(({ is_running: isRunning }) => isRunning)
  const problem = metricProblem(metric) ?? (isDirty || isOld(saved.query) ? undefined : 'No changes to save')
  const save = () =>
    change.mutate(
      { query: withoutName(afterEdit(saved.query, metric)) },
      {
        onSuccess: () => {
          setEdited(null)
          setAsks(false)
          toast.success('Shared metric saved')
        },
      },
    )
  const button = <SaveButton pending={change.isPending} problem={problem} onClick={() => (running.length > 0 ? setAsks(true) : save())} />
  return (
    <>
      <SceneHeader
        name={saved.name}
        onRename={(name) => detail.mutateAsync({ name })}
        description={saved.description}
        onDescribe={(description) => detail.mutateAsync({ description })}
        icon={<Scale size={16} />}
        back={back(teamId)}
        actions={button}
      />
      <ScenePanel>
        <ScenePanelSection title="Tags">
          <TagEditor tags={saved.tags} onChange={(tags) => detail.mutateAsync({ tags })} />
        </ScenePanelSection>
        <ScenePanelSection>
          <ScenePanelAction danger icon={<Trash2 size={14} aria-hidden />} label="Delete" onClick={() => setDeleting(true)} />
        </ScenePanelSection>
      </ScenePanel>
      <Layout
        side={
          saved.linked_experiments.length > 0 && (
            <Panel title="Used in experiments" description={plural(saved.linked_experiments.length, 'experiment')}>
              <ExperimentLinks experiments={saved.linked_experiments} mark={<Badge tone="success">Running</Badge>} />
            </Panel>
          )
        }
      >
        {change.error && !asks && <Banner tone="danger">{change.error.message}</Banner>}
        {isOld(saved.query) && (
          <Banner tone="warning">
            This metric is from an older version of PostHog and cannot be calculated here. These are its events: save it to replace it. People
            then count from the moment they saw a variant.
          </Banner>
        )}
        <MetricEditor metric={metric} onChange={setEdited} />
      </Layout>
      {button}
      <UnsavedGuard when={isDirty && !change.isPending} />
      <AskDialog
        open={asks}
        onClose={() => setAsks(false)}
        title="Save changes to this metric?"
        error={change.error}
        actions={
          <>
            <Button onClick={() => setAsks(false)}>Cancel</Button>
            <Button variant="primary" loading={change.isPending} onClick={save}>
              Save
            </Button>
          </>
        }
      >
        <p>
          This metric is used by {running.length === 1 ? 'a running experiment' : `${running.length} running experiments`}. The change applies to{' '}
          {running.length === 1 ? 'its' : 'their'} results at once:
        </p>
        <ExperimentLinks experiments={running} />
      </AskDialog>
      {isDeleting && (
        <DeleteSharedMetric
          metric={saved}
          onClose={() => setDeleting(false)}
          onDeleted={() => void navigate({ to: '/project/$teamId/experiments', params: { teamId }, search: { tab: 'shared-metrics' }, ignoreBlocker: true })}
        />
      )}
    </>
  )
}

function SaveButton({ pending, problem, onClick }: { pending: boolean; problem: string | undefined; onClick: () => void }) {
  return (
    <Button variant="primary" loading={pending} disabledReason={problem} onClick={onClick}>
      Save
    </Button>
  )
}

function Layout({ children, side }: { children: ReactNode; side?: ReactNode }) {
  return (
    <div className="mb-4 flex flex-col gap-4 lg:flex-row lg:items-start">
      <div className="min-w-0 flex-1">
        <Panel>
          <div className="flex flex-col gap-4">{children}</div>
        </Panel>
      </div>
      {side && <div className="lg:w-80">{side}</div>}
    </div>
  )
}
