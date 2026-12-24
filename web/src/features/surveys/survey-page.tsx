import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Badge } from '@/components/badge'
import { Button, LinkButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { SceneHeader } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { type Tab, Tabs } from '@/components/tabs'
import { History } from '@/features/discussion'
import { useNotifications } from '@/features/errors/notification-list'
import { useListMemory } from '@/lib/list-memory'

import { surveyQuery, surveysKey, updateSurvey } from './api'
import { DraftReview } from './draft-review'
import { publicUrl, statusOf, type Survey } from './model'
import { Notifications } from './notifications'
import { Responses, Results } from './results'
import { filterOf } from './results-filters'
import { ANSWERED, type SurveySearch, type SurveyTab, WAY_BACK } from './routes'
import { StatusBadge, useSurveyQuestions } from './survey-actions'
import { SurveyPanel } from './survey-panel'
import { TurnOn } from './turn-on'

const route = getRouteApi('/signed-in/project/$teamId/surveys/$surveyId')

export function SurveyPage() {
  const { team } = useCurrentProject()
  const { surveyId } = route.useParams()
  const query = useQuery(surveyQuery(team.id, surveyId))
  useRecent('survey', surveyId, query.data?.name ?? '')
  if (!query.data) {
    return query.error ? <ErrorState isPage error={query.error} onRetry={() => void query.refetch()} /> : <LoadingState />
  }
  return <Page key={surveyId} survey={query.data} />
}

/** As in PostHog, the time is for one visit only. */
const KEPT: (keyof SurveySearch)[] = ['filters', 'answers', 'archived']

function Page({ survey }: { survey: Survey }) {
  const { team } = useCurrentProject()
  const queryClient = useQueryClient()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [filtering, setFiltering] = useState(false)
  useListMemory({ key: `survey ${survey.id}`, search, navigate: (next) => void navigate({ search: next, replace: true }), keep: KEPT })
  const { ask, dialogs } = useSurveyQuestions({
    onDeleted: () => void navigate({ to: '/project/$teamId/surveys', params: { teamId: team.id } }),
  })
  const notifications = useNotifications(ANSWERED, { property: '$survey_id', value: survey.id }).data ?? []
  const status = statusOf(survey)
  const isDraft = status === 'draft'
  const params = { teamId: team.id, surveyId: survey.id }
  const save = async (change: { name?: string; description?: string }) => {
    const saved = await updateSurvey(team.id, survey.id, change)
    queryClient.setQueryData(surveyQuery(team.id, survey.id).queryKey, saved)
    await queryClient.invalidateQueries({ queryKey: surveysKey(team.id) })
  }
  const change = (next: SurveySearch) => void navigate({ search: (now) => ({ ...now, ...next }), replace: true })
  const open = (tab: SurveyTab) => change({ tab: tab === 'summary' ? undefined : tab })
  const results = { survey, search, onChange: change, open: filtering, onOpenChange: setFiltering }
  const tabs: Tab<SurveyTab>[] = [
    {
      value: 'summary',
      label: 'Summary',
      content: isDraft ? <DraftReview survey={survey} onLaunch={() => ask('launch', survey)} /> : <Results {...results} onResponses={() => open('responses')} />,
    },
    ...(isDraft ? [] : [{ value: 'responses' as const, label: 'Responses', content: <Responses {...results} /> }]),
    {
      value: 'notifications',
      label: (
        <span className="flex items-center gap-1.5">
          Notifications
          {notifications.length > 0 && <Badge>{notifications.length}</Badge>}
        </span>
      ),
      content: (
        <div className="mx-auto w-full max-w-300">
          <Notifications surveyId={survey.id} />
        </div>
      ),
    },
    {
      value: 'history',
      label: 'History',
      content: (
        <div className="mx-auto w-full max-w-4xl">
          <History scope="Survey" itemId={survey.id} />
        </div>
      ),
    },
  ]
  // A draft has no responses.
  const tab = tabs.find(({ value }) => value === search.tab)?.value ?? 'summary'
  return (
    <>
      <SurveyPanel survey={survey} filter={filterOf(search)} ask={ask} />
      <SceneHeader
        back={
          <BackLink to="/project/$teamId/surveys" memoryKey={WAY_BACK}>
            Surveys
          </BackLink>
        }
        name={survey.name}
        onRename={(name) => save({ name })}
        description={survey.description}
        onDescribe={(description) => save({ description })}
        suffix={<StatusBadge survey={survey} />}
        actions={
          <>
            <StarButton type="survey" ref={survey.id} name={survey.name} href={`/project/${team.id}/surveys/${survey.id}`} />
            <LinkButton to="/project/$teamId/surveys/$surveyId/edit" params={params}>
              Edit
            </LinkButton>
            {!survey.archived && status === 'running' && (
              <Button variant="danger" onClick={() => ask('stop', survey)}>
                Stop
              </Button>
            )}
            {!survey.archived && status === 'complete' && <Button onClick={() => ask('resume', survey)}>Resume</Button>}
          </>
        }
      />
      <div className="flex flex-col gap-4">
        {survey.type !== 'external_survey' ? <TurnOn /> : status === 'running' && <CopyField value={publicUrl(survey.id)} label="Link of the survey" />}
        <Tabs label="Survey" value={tab} onChange={open} tabs={tabs} />
      </div>
      {dialogs}
    </>
  )
}
