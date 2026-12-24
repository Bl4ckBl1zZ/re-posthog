import { getRouteApi } from '@tanstack/react-router'
import { Archive, ArchiveRestore, ChartLine, ClipboardList, Copy, CopyPlus, FolderInput, Pencil, Trash2, Undo2 } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { MoveToFolder } from '@/app/folders'
import { useCurrentProject } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TagEditor } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { Discussion } from '@/features/discussion'

import { type FeatureFlag, type FlagChange, useDependentFlags, useFlag } from './api'
import { FlagCode } from './code'
import { BackToFlags } from './edit-page'
import { FlagExperiments } from './experiments-tab'
import { FlagFeedback } from './feedback-tab'
import { copyKey, useFlagActions, useFlagChange } from './flag-actions'
import { FlagHistory } from './history'
import { insightOfFlag, surveyOfFlag } from './links'
import { describeRollout, kindOf } from './model'
import { Overview } from './overview'
import { FlagProjects } from './projects-tab'
import type { TABS } from './routes'
import { FlagSchedule } from './schedule'
import { staleReason } from './stale'
import { FlagTest } from './test-flag'
import { FlagUsage } from './usage'

const route = getRouteApi('/signed-in/project/$teamId/feature_flags/$flagId')
type FlagTab = (typeof TABS)[number]

export function FlagPage() {
  const { team } = useCurrentProject()
  const { flagId } = route.useParams()
  const query = useFlag(team.id, Number(flagId))
  if (query.error && !query.data) return <ErrorState isPage error={query.error} onRetry={() => void query.refetch()} />
  if (!query.data) return <LoadingState />
  return <Page key={query.data.id} flag={query.data} teamId={team.id} />
}

function Page({ flag, teamId }: { flag: FeatureFlag; teamId: number }) {
  const { tab = 'overview' } = route.useSearch()
  const navigate = route.useNavigate()
  const change = useFlagChange()
  const [moving, setMoving] = useState(false)
  const actions = useFlagActions({
    onDeleted: () => void navigate({ to: '/project/$teamId/feature_flags', params: { teamId }, search: {} }),
  })
  const ref = String(flag.id)
  useRecent('feature_flag', ref, flag.key)
  const canEdit = flag.can_edit && !flag.deleted
  const lacksRight = flag.can_edit ? undefined : 'You may not edit this flag.'
  const off = lacksRight === undefined ? {} : { disabledReason: lacksRight }
  const save = (next: FlagChange) => change.mutateAsync({ id: flag.id, change: next })
  const setTab = (next: FlagTab) =>
    void navigate({ search: (before) => ({ ...before, tab: next === 'overview' ? undefined : next }) })
  const isConfig = kindOf(flag) === 'config'

  const tabs: { value: FlagTab; label: string; content: ReactNode }[] = [
    { value: 'overview', label: 'Overview', content: <Overview flag={flag} teamId={teamId} onToggle={() => actions.ask('state', flag)} /> },
    { value: 'usage', label: 'Usage', content: <FlagUsage flag={flag} /> },
    { value: 'projects', label: 'Projects', content: <FlagProjects flag={flag} /> },
    { value: 'schedule', label: 'Schedule', content: <FlagSchedule flag={flag} /> },
    { value: 'history', label: 'History', content: <FlagHistory flag={flag} /> },
    ...(isConfig ? [] : [{ value: 'feedback' as const, label: 'User feedback', content: <FlagFeedback flag={flag} /> }]),
    { value: 'experiments', label: 'Experiments', content: <FlagExperiments flag={flag} /> },
    ...(isConfig ? [] : [{ value: 'test' as const, label: 'Testing', content: <FlagTest flag={flag} /> }]),
    { value: 'code', label: 'Code', content: <FlagCode flag={flag} /> },
  ]
  return (
    <>
      <SceneHeader
        name={flag.key}
        description={flag.name}
        onDescribe={(name) => save({ name })}
        canEdit={canEdit}
        back={<BackToFlags />}
        actions={
          <>
            <StarButton type="feature_flag" ref={ref} name={flag.key} href={`/project/${teamId}/feature_flags/${ref}`} />
            {flag.deleted ? (
              <Button icon={<Undo2 size={14} aria-hidden />} loading={actions.isPending} onClick={() => actions.restore(flag)}>
                Restore
              </Button>
            ) : lacksRight !== undefined ? (
              <Button icon={<Pencil size={14} aria-hidden />} disabledReason={lacksRight}>
                Edit
              </Button>
            ) : (
              <LinkButton icon={<Pencil size={14} aria-hidden />} to="/project/$teamId/feature_flags/$flagId/edit" params={{ teamId, flagId: ref }}>
                Edit
              </LinkButton>
            )}
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection title="Tags">
          <TagEditor tags={flag.tags} canEdit={canEdit} onChange={(tags) => save({ tags })} />
        </ScenePanelSection>
        <ScenePanelSection title="About">
          <p className="px-1.5 py-1 text-muted">
            Created <TimeAgo value={flag.created_at} />
            {flag.created_by && ` by ${flag.created_by.first_name || flag.created_by.email}`}, last modified <TimeAgo value={flag.updated_at} />
          </p>
        </ScenePanelSection>
        <ScenePanelSection>
          <ScenePanelAction icon={<CopyPlus size={14} aria-hidden />} label="Duplicate" onClick={() => actions.duplicate(flag)} />
          <ScenePanelAction icon={<Copy size={14} aria-hidden />} label="Copy key" onClick={() => copyKey(flag.key)} />
          {!flag.deleted && <ScenePanelAction icon={<FolderInput size={14} aria-hidden />} label="Move to folder" onClick={() => setMoving(true)} />}
          <ScenePanelAction icon={<ChartLine size={14} aria-hidden />} label="Try out in Insights" href={insightOfFlag(teamId, flag.key)} />
          {!flag.deleted && !isConfig && (
            <ScenePanelAction icon={<ClipboardList size={14} aria-hidden />} label="Create survey" href={surveyOfFlag(teamId, flag.id)} />
          )}
        </ScenePanelSection>
        <ScenePanelSection>
          {flag.deleted ? (
            <ScenePanelAction icon={<Undo2 size={14} aria-hidden />} label="Restore feature flag" onClick={() => actions.restore(flag)} {...off} />
          ) : (
            <>
              {flag.archived ? (
                <ScenePanelAction icon={<ArchiveRestore size={14} aria-hidden />} label="Unarchive" onClick={() => actions.unarchive(flag)} {...off} />
              ) : (
                <ScenePanelAction icon={<Archive size={14} aria-hidden />} label="Archive" onClick={() => actions.ask('archive', flag)} {...off} />
              )}
              <ScenePanelAction danger icon={<Trash2 size={14} aria-hidden />} label="Delete feature flag" onClick={() => actions.ask('delete', flag)} {...off} />
            </>
          )}
        </ScenePanelSection>
        <ScenePanelSection title="Discussion">
          <Discussion scope="FeatureFlag" itemId={ref} />
        </ScenePanelSection>
      </ScenePanel>
      <Banners flag={flag} teamId={teamId} actions={actions} onUsage={() => setTab('usage')} />
      <Tabs<FlagTab> label="Parts of this flag" value={tabs.some(({ value }) => value === tab) ? tab : 'overview'} onChange={setTab} tabs={tabs} />
      {actions.dialogs}
      <MoveToFolder type="feature_flag" ref={ref} open={moving} onClose={() => setMoving(false)} />
    </>
  )
}

interface BannersProps {
  flag: FeatureFlag
  teamId: number
  actions: ReturnType<typeof useFlagActions>
  onUsage: () => void
}

/** What is special about the flag now, with the way out of it. */
function Banners({ flag, teamId, actions, onUsage }: BannersProps) {
  const isStale = flag.status === 'STALE' && !flag.archived && !flag.deleted
  const dependents = useDependentFlags(teamId, flag.id, isStale)
  const concept = flag.features.find(({ stage }) => stage === 'concept')
  const one = (tone: 'warning' | 'danger' | 'info', text: ReactNode, action?: ReactNode) => (
    <Banner tone={tone}>
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0 flex-1">{text}</div>
        {action}
      </div>
    </Banner>
  )
  const banners = [
    flag.deleted &&
      one(
        'danger',
        'This feature flag has been deleted. SDKs get no answer for it.',
        <Button size="sm" loading={actions.isPending} disabled={!flag.can_edit} onClick={() => actions.restore(flag)}>
          Restore
        </Button>,
      ),
    flag.archived &&
      !flag.deleted &&
      one(
        'warning',
        'This feature flag is archived. It is disabled and hidden from the list.',
        <Button size="sm" loading={actions.isPending} disabled={!flag.can_edit} onClick={() => actions.unarchive(flag)}>
          Unarchive
        </Button>,
      ),
    flag.broken &&
      one('danger', 'The stored conditions of this flag cannot be read, so nobody gets an answer for it. Turn it off, or edit it to replace them.'),
    isStale &&
      one(
        'warning',
        <>
          <p className="font-medium">This flag may no longer be needed</p>
          <p>
            {staleReason(flag)} Rollout: {describeRollout(flag)}.
          </p>
          {flag.experiment_set_metadata.length > 0 && <p>This flag is linked to an experiment.</p>}
          {(dependents.data ?? []).length > 0 && <p>Other flags depend on this flag.</p>}
          <p>Review usage and code references before disabling or archiving this flag.</p>
        </>,
        <Button size="sm" onClick={onUsage}>
          View usage
        </Button>,
      ),
    concept && one('info', <>This flag belongs to the early access feature “{concept.name}”, which is only a concept. People can show interest, but do not get it yet.</>),
  ].filter(Boolean)
  if (banners.length === 0) return null
  return (
    <div className="flex flex-col gap-2 pb-4">
      {banners.map((banner, index) => (
        <div key={index}>{banner}</div>
      ))}
    </div>
  )
}
