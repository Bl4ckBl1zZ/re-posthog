import { useQuery } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { FlaskConical, Pencil, Play, Square } from 'lucide-react'
import type { ReactNode } from 'react'

import { FolderOf } from '@/app/folders'
import { useCurrentProject } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Menu, MenuItems } from '@/components/menu'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { TagEditor } from '@/components/tag-editor'
import { Discussion, History } from '@/features/discussion'

import { type Experiment, experimentQuery, healthQuery } from './api'
import { isLive, useChange, useExperimentActions } from './experiment-actions'
import { Findings } from './findings'
import { isOld } from './metric'
import { placedMetrics } from './metric-lists'
import { MetaBar } from './meta-bar'
import { MetricResults } from './metric-results'
import { MetricsTab } from './metrics-tab'
import { CodeTab, FeedbackTab, RecordingsTab } from './other-tabs'
import type { TABS } from './routes'
import { SettingsTab } from './settings-tab'
import { VariantsTab } from './variants-tab'

const route = getRouteApi('/signed-in/project/$teamId/experiments/$experimentId')
type ExperimentTab = (typeof TABS)[number]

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

function Detail({ experiment }: { experiment: Experiment }) {
  const { team } = useCurrentProject()
  const { tab = 'metrics' } = route.useSearch()
  const navigate = route.useNavigate()
  const health = useQuery(healthQuery(team.id, experiment))
  const change = useChange(experiment)
  const actions = useExperimentActions({
    onDeleted: () => void navigate({ to: '/project/$teamId/experiments', params: { teamId: team.id }, search: {} }),
  })
  const ref = String(experiment.id)
  const href = `/project/${team.id}/experiments/${ref}`
  useRecent('experiment', ref, experiment.name)
  const setTab = (next: ExperimentTab) => void navigate({ search: next === 'metrics' ? {} : { tab: next } })

  const tabs: { value: ExperimentTab; label: string; content: ReactNode }[] = [
    { value: 'metrics', label: 'Metrics', content: <Metrics experiment={experiment} /> },
    { value: 'settings', label: 'Settings', content: <SettingsTab experiment={experiment} /> },
    { value: 'code', label: 'Code', content: <CodeTab experiment={experiment} /> },
    { value: 'variants', label: 'Variants', content: <VariantsTab experiment={experiment} /> },
    { value: 'recordings', label: 'Recordings', content: <RecordingsTab experiment={experiment} /> },
    { value: 'feedback', label: 'User feedback', content: <FeedbackTab experiment={experiment} /> },
    { value: 'history', label: 'History', content: <History scope="Experiment" itemId={ref} /> },
  ]
  // The banner says that a paused one has a disabled flag.
  const findings = (health.data?.findings ?? []).filter(({ code }) => experiment.status !== 'paused' || code !== 'flag_off_while_running')
  return (
    <>
      <SceneHeader
        name={experiment.name}
        onRename={(name) => change.mutateAsync({ name })}
        icon={<FlaskConical size={16} />}
        back={
          <BackLink to="/project/$teamId/experiments" memoryKey="experiments">
            Experiments
          </BackLink>
        }
        actions={
          <>
            <StarButton type="experiment" ref={ref} name={experiment.name} href={href} />
            <Menu align="end" trigger={<Button>Actions</Button>}>
              <MenuItems items={actions.menu(experiment)} />
            </Menu>
            {experiment.status === 'draft' && (
              <Button variant="primary" icon={<Play size={14} aria-hidden />} loading={actions.isPending} onClick={() => actions.launch(experiment)}>
                Launch
              </Button>
            )}
            {isLive(experiment) && (
              <Button variant="primary" icon={<Square size={14} aria-hidden />} onClick={() => actions.ask('end', experiment)}>
                End experiment
              </Button>
            )}
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection title="Tags">
          <TagEditor tags={experiment.tags} onChange={(tags) => change.mutateAsync({ tags })} />
        </ScenePanelSection>
        <ScenePanelSection title="Folder">
          <FolderOf type="experiment" ref={ref} name={experiment.name} href={href} />
        </ScenePanelSection>
        {actions.sections(experiment).map((group, index) => (
          <ScenePanelSection key={index}>
            {group.map(({ label, icon, onSelect, href: to, danger, disabledReason }) => (
              <ScenePanelAction
                key={String(label)}
                icon={icon}
                label={String(label)}
                {...(to !== undefined ? { href: to } : onSelect && { onClick: onSelect })}
                {...(danger && { danger })}
                {...(disabledReason !== undefined && { disabledReason })}
              />
            ))}
          </ScenePanelSection>
        ))}
        <ScenePanelSection title="Discussion">
          <Discussion scope="Experiment" itemId={ref} />
        </ScenePanelSection>
      </ScenePanel>
      <div className="flex flex-col gap-4 pb-4">
        {experiment.archived && <Banner>This experiment is archived. It is hidden from the list.</Banner>}
        {experiment.status === 'paused' && (
          <Banner tone="warning">
            <WithButton label="Resume experiment" onClick={() => actions.ask('resume', experiment)}>
              The flag is disabled, so nobody gets a variant until you resume.
            </WithButton>
          </Banner>
        )}
        {experiment.status === 'exposure_frozen' && (
          <Banner>
            <WithButton label="Unfreeze exposure" onClick={() => actions.ask('unfreeze', experiment)}>
              Exposure is frozen. Nobody new gets a variant. Those who have one keep it, and still count.
            </WithButton>
          </Banner>
        )}
        <Findings findings={findings} />
        <MetaBar experiment={experiment} />
        {experiment.end_date !== null && experiment.conclusion !== null && (
          <section aria-label="Conclusion" className="rounded-lg border border-line bg-surface px-4 py-3">
            <div className="flex items-center gap-1">
              <h2 className="font-semibold">Conclusion</h2>
              <IconButton size="sm" label="Edit the conclusion" icon={<Pencil size={14} aria-hidden />} onClick={() => actions.ask('conclusion', experiment)} />
            </div>
            {experiment.conclusion_comment ? (
              <p className="whitespace-pre-wrap wrap-anywhere">{experiment.conclusion_comment}</p>
            ) : (
              <p className="text-muted">Add a note about why this experiment ended</p>
            )}
          </section>
        )}
        {experiment.end_date !== null && experiment.conclusion === null && (
          <Banner>
            <WithButton label="Add a conclusion" onClick={() => actions.ask('conclusion', experiment)}>
              The experiment ended without a conclusion.
            </WithButton>
          </Banner>
        )}
      </div>
      <Tabs<ExperimentTab> label="Parts of this experiment" value={tab} onChange={setTab} tabs={tabs} />
      {actions.dialogs}
    </>
  )
}

function WithButton({ label, onClick, children }: { label: string; onClick: () => void; children: ReactNode }) {
  return (
    <span className="flex flex-wrap items-center gap-2">
      <span className="min-w-0 flex-1">{children}</span>
      <Button size="sm" onClick={onClick}>
        {label}
      </Button>
    </span>
  )
}

/** With a single primary metric, all about it stands below the table. */
function Metrics({ experiment }: { experiment: Experiment }) {
  const [first, ...others] = placedMetrics(experiment, 'primary')
  const only = first && others.length === 0 && !isOld(first.metric) ? first.metric : null
  return (
    <div className="flex flex-col gap-6">
      <MetricsTab experiment={experiment} />
      {only && experiment.start_date !== null && (
        <section aria-label="Details of the primary metric" className="rounded-lg border border-line bg-surface">
          <h2 className="border-b border-line px-4 py-3 text-base font-semibold">Details of the primary metric</h2>
          <MetricResults experiment={experiment} metric={only} />
        </section>
      )}
    </div>
  )
}
