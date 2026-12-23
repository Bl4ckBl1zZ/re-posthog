import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { FolderInput, Pencil } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { CodeBlock, CopyButton } from '@/components/code-block'
import { MultiCombobox } from '@/components/combobox'
import { Dialog, DialogActions } from '@/components/dialog'
import { Field } from '@/components/field'
import { PageHeader, Panel } from '@/components/page'
import { useCohortChoices } from '@/components/property-filter/api'
import { ErrorState, LoadingState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'

import { type Condition, copyFlag, type CopyResult, type FeatureFlag, flagsKey, useFlag } from './api'
import { FlagCode } from './code'
import { Reach, useAudience } from './conditions'
import { BackToFlags } from './edit-page'
import { ActiveSwitch, FlagMenu, FlagType } from './flags-page'
import { FlagHistory } from './history'
import { describeCondition, HIDDEN, isEnrolled, variantsOf } from './model'
import type { TABS } from './routes'
import { FlagSchedule } from './schedule'
import { FlagTest } from './test-flag'
import { FlagUsage } from './usage'

const route = getRouteApi('/signed-in/project/$teamId/feature_flags/$flagId')

export function FlagPage() {
  const { team } = useCurrentProject()
  const { flagId } = route.useParams()
  const { tab = 'overview' } = route.useSearch()
  const navigate = route.useNavigate()
  const [copying, setCopying] = useState(false)
  const query = useFlag(team.id, Number(flagId))
  const flag = query.data
  if (query.error && !flag) return <ErrorState isPage error={query.error} onRetry={() => void query.refetch()} />
  if (!flag) return <LoadingState />
  return (
    <>
      <PageHeader
        title={flag.key}
        description={flag.name}
        back={<BackToFlags />}
        actions={
          <>
            <ActiveSwitch flag={flag} />
            <CopyButton text={flag.key} label="Copy key" />
            <FlagMenu flag={flag} onDeleted={() => void navigate({ to: '/project/$teamId/feature_flags', params: { teamId: team.id }, search: {} })} />
            {!flag.deleted && (
              <>
                <Button icon={<FolderInput size={14} aria-hidden />} onClick={() => setCopying(true)}>
                  Copy to project
                </Button>
                <LinkButton
                  variant="primary"
                  icon={<Pencil size={14} aria-hidden />}
                  to="/project/$teamId/feature_flags/$flagId/edit"
                  params={{ teamId: team.id, flagId }}
                >
                  Edit
                </LinkButton>
              </>
            )}
          </>
        }
      />
      {flag.broken && (
        <div className="pb-4">
          <Banner tone="danger">
            The stored conditions of this flag cannot be read, so nobody gets an answer for it. Turn it off, or edit it to
            replace them.
          </Banner>
        </div>
      )}
      <Tabs<(typeof TABS)[number]>
        label="Parts of this flag"
        value={tab}
        onChange={(next) => void navigate({ search: { tab: next === 'overview' ? undefined : next }, replace: true })}
        tabs={[
          { value: 'overview', label: 'Overview', content: <Overview flag={flag} teamId={team.id} /> },
          { value: 'usage', label: 'Usage', content: <FlagUsage flagKey={flag.key} /> },
          { value: 'schedule', label: 'Schedule', content: <FlagSchedule flag={flag} /> },
          { value: 'test', label: 'Test', content: <FlagTest flag={flag} /> },
          { value: 'code', label: 'Code', content: <FlagCode flag={flag} /> },
          { value: 'history', label: 'History', content: <FlagHistory id={flag.id} /> },
        ]}
      />
      {copying && <CopyDialog flag={flag} onClose={() => setCopying(false)} />}
    </>
  )
}

const RUNTIMES = { all: 'Apps and servers', client: 'Only in browsers and apps', server: 'Only on servers' }

function Overview({ flag, teamId }: { flag: FeatureFlag; teamId: number }) {
  const groupType = flag.filters?.aggregation_group_type_index ?? null
  const audience = useAudience(teamId, groupType)
  const conditions = flag.filters?.groups ?? []
  // Flags that were copied, or made with the API, have only the ids of their cohorts.
  const lacksNames = conditions.some(({ properties }) => properties.some((one) => one.type === 'cohort' && !one.cohort_name))
  const cohorts = useCohortChoices(teamId, '', lacksNames).data
  const named = (condition: Condition): Condition => ({
    ...condition,
    properties: condition.properties.map((one) => {
      const name = one.type === 'cohort' ? cohorts?.find(({ id }) => id === Number(one.value))?.name : undefined
      return one.type === 'cohort' && !one.cohort_name && name ? { ...one, cohort_name: name } : one
    }),
  })
  const variants = variantsOf(flag.filters)
  const payloads = flag.filters?.payloads ?? {}
  const show = (payload: unknown) =>
    payload === HIDDEN ? 'Secret' : typeof payload === 'string' ? payload : JSON.stringify(payload)
  const facts: [string, ReactNode][] = [
    ['Type', <FlagType key="type" flag={flag} />],
    ['Decides for', groupType === null ? 'Each person' : `Each group: ${audience}`],
    ['Used', RUNTIMES[flag.evaluation_runtime]],
    ['Shares by', flag.bucketing_identifier === 'device_id' ? 'Device' : 'Person'],
    ...(flag.ensure_experience_continuity ? [['At sign-in', 'Keeps the result'] as [string, string]] : []),
    [
      'Created',
      <span key="created">
        <TimeAgo value={flag.created_at} />
        {flag.created_by && ` by ${flag.created_by.first_name || flag.created_by.email}`}
      </span>,
    ],
    ['Last change', <TimeAgo key="updated" value={flag.updated_at} />],
    ['Version', flag.version],
  ]
  return (
    <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
      <div className="flex min-w-0 flex-col gap-5">
        {!flag.broken && (
          <Panel title="Who gets it" description="The first condition that fits counts.">
            <ol className="flex flex-col gap-3">
              {isEnrolled(flag.filters) && <li>People who joined early access. They come first.</li>}
              {conditions.map((condition, index) => (
                <li key={index} className="flex flex-col gap-0.5">
                  <span className="wrap-anywhere first-letter:uppercase inline-block">{describeCondition(named(condition), `all ${audience}`)}</span>
                  {condition.description && <span className="text-muted">{condition.description}</span>}
                  <Reach teamId={teamId} condition={condition} groupType={condition.aggregation_group_type_index ?? groupType} />
                </li>
              ))}
              {conditions.length === 0 && <li className="text-muted">There are no conditions.</li>}
            </ol>
            {flag.filters?.holdout && (
              <p className="pt-3 text-muted">{flag.filters.holdout.exclusion_percentage}% are held out of experiments and never get it.</p>
            )}
          </Panel>
        )}
        {variants.length > 0 && (
          <Panel flush title="Variants">
            <DataTable
              label="Variants"
              rows={variants}
              rowKey={({ key }) => key}
              columns={[
                {
                  id: 'key',
                  header: 'Key',
                  cell: (variant) => (
                    <span className="flex flex-col">
                      <span className="font-mono text-xs font-medium">{variant.key}</span>
                      {variant.name && <span className="text-xs text-muted">{variant.name}</span>}
                    </span>
                  ),
                },
                {
                  id: 'payload',
                  header: 'Payload',
                  belowOnPhone: true,
                  cell: ({ key }) =>
                    payloads[key] == null ? '–' : <code className="font-mono text-xs wrap-anywhere">{show(payloads[key])}</code>,
                },
                { id: 'share', header: 'Share', align: 'right', cell: (variant) => `${variant.rollout_percentage}%` },
              ]}
            />
          </Panel>
        )}
        {variants.length === 0 && payloads.true != null && (
          <Panel title="Payload">
            <CodeBlock label="Payload" code={show(payloads.true)} />
          </Panel>
        )}
      </div>
      <Panel title="About">
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1.5">
          {facts.map(([name, value]) => (
            <div key={name} className="contents">
              <dt className="text-muted">{name}</dt>
              <dd className="min-w-0 wrap-anywhere">{value}</dd>
            </div>
          ))}
          {flag.tags.length > 0 && (
            <div className="contents">
              <dt className="text-muted">Tags</dt>
              <dd className="flex flex-wrap gap-1">
                {flag.tags.map((tag) => (
                  <Badge key={tag}>{tag}</Badge>
                ))}
              </dd>
            </div>
          )}
          {flag.features.map((feature) => (
            <div key={feature.id} className="contents">
              <dt className="text-muted">Early access</dt>
              <dd>
                <Link
                  className="text-accent underline"
                  to="/project/$teamId/early_access_features"
                  params={{ teamId }}
                  search={{ feature: feature.id }}
                >
                  {feature.name}
                </Link>
              </dd>
            </div>
          ))}
          {flag.experiment_set_metadata.map((experiment) => (
            <div key={experiment.id} className="contents">
              <dt className="text-muted">Experiment</dt>
              <dd>{experiment.name}</dd>
            </div>
          ))}
        </dl>
      </Panel>
    </div>
  )
}

function CopyDialog({ flag, onClose }: { flag: FeatureFlag; onClose: () => void }) {
  const { team, organization } = useCurrentProject()
  const queryClient = useQueryClient()
  const [targets, setTargets] = useState<string[]>([])
  const [off, setOff] = useState(true)
  const [withSchedule, setWithSchedule] = useState(false)
  const nameOf = (id: number) => {
    const target = organization.teams.find((item) => item.id === id)
    const project = organization.projects.find((item) => item.id === target?.project_id)
    return target ? `${project?.name ?? ''} – ${target.name}` : `Project ${id}`
  }
  const copy = useMutation({
    mutationFn: () =>
      copyFlag(team.id, flag.id, {
        target_project_ids: targets.map(Number),
        disable_copied_flag: off,
        copy_schedule: withSchedule,
      }),
    onSuccess: ({ success, failed }: CopyResult) => {
      for (const { team_id: id } of success) void queryClient.invalidateQueries({ queryKey: flagsKey(id) })
      if (failed.length === 0 && success.every((item) => item.flag_dependency_warnings.length === 0)) {
        toast.success('Flag copied')
        onClose()
      }
    },
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={`Copy ${flag.key}`} description="A flag with the same key in the other project is replaced.">
      <div className="flex flex-col gap-4">
        {copy.error && <Banner tone="danger">{copy.error.message}</Banner>}
        {copy.data?.failed.map(({ project_id: id, error_message: message }) => (
          <Banner key={id} tone="danger">
            {nameOf(id)}: {message}
          </Banner>
        ))}
        {copy.data?.success.map(({ team_id: id, flag_dependency_warnings: warnings }) => (
          <Banner key={id} tone={warnings.length > 0 ? 'warning' : 'success'}>
            {nameOf(id)}: {warnings.length > 0 ? `Copied and turned off. ${warnings.join(' ')}` : 'Copied.'}
          </Banner>
        ))}
        <Field label="Copy to">
          <MultiCombobox
            aria-label="Copy to"
            placeholder="Pick projects"
            options={organization.teams
              .filter(({ id }) => id !== team.id)
              .map(({ id }) => ({ value: String(id), label: nameOf(id) }))}
            values={targets}
            onChange={setTargets}
          />
        </Field>
        <Checkbox label="Turn the copy off" hint="Turn it on there when you are ready." checked={off} onChange={setOff} />
        <Checkbox label="Copy scheduled changes too" checked={withSchedule} onChange={setWithSchedule} />
        <DialogActions>
          <Button onClick={onClose}>{copy.data ? 'Close' : 'Cancel'}</Button>
          <Button variant="primary" disabled={targets.length === 0} loading={copy.isPending} onClick={() => copy.mutate()}>
            Copy flag
          </Button>
        </DialogActions>
      </div>
    </Dialog>
  )
}
