import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Ellipsis } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { IconButton, LinkButton } from '@/components/button'
import { CopyField } from '@/components/code-block'
import { DateRangePicker } from '@/components/date-range-picker'
import { PageHeader, Panel } from '@/components/page'
import { describeFilter } from '@/components/property-filter'
import { ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { formatDateTime, plural } from '@/lib/format'

import { surveyQuery } from './api'
import { languageName, languagesOf, publicUrl, type Survey, statusOf, toDraft } from './model'
import { SurveyPreview } from './preview'
import { Responses, Results } from './results'
import { LifecycleButton, StatusBadge, SurveyMenu } from './survey-actions'
import { TurnOn } from './surveys-page'

const route = getRouteApi('/signed-in/project/$teamId/surveys/$surveyId')

export function SurveyPage() {
  const { team } = useCurrentProject()
  const { surveyId } = route.useParams()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const query = useQuery(surveyQuery(team.id, surveyId))
  if (!query.data) {
    return query.error ? (
      <ErrorState isPage error={query.error} onRetry={() => void query.refetch()} />
    ) : (
      <LoadingState />
    )
  }
  const survey = query.data
  // Without dates, everything since the launch.
  const filter = { date_from: search.from ?? 'all', date_to: search.to ?? null }
  const tab = search.tab ?? 'results'
  const params = { teamId: team.id, surveyId }
  return (
    <>
      <PageHeader
        title={survey.name}
        {...(survey.description && { description: survey.description })}
        back={
          <Link to="/project/$teamId/surveys" params={{ teamId: team.id }} className="hover:text-text">
            Surveys
          </Link>
        }
        actions={
          <>
            <StatusBadge survey={survey} />
            <SurveyMenu
              survey={survey}
              trigger={<IconButton label="More actions" icon={<Ellipsis size={16} aria-hidden />} />}
              onDeleted={() => void navigate({ to: '/project/$teamId/surveys', params: { teamId: team.id } })}
            />
            <LinkButton to="/project/$teamId/surveys/$surveyId/edit" params={params}>
              Edit
            </LinkButton>
            <LifecycleButton survey={survey} />
          </>
        }
      />
      <div className="flex flex-col gap-4">
        {survey.type === 'external_survey' ? (
          <Panel
            title="Link"
            description={
              statusOf(survey) === 'running' ? 'Anybody with it can answer.' : 'It works while the survey is running.'
            }
          >
            <CopyField value={publicUrl(survey.id)} label="Link of the survey" />
          </Panel>
        ) : (
          <TurnOn />
        )}
        {tab !== 'setup' && (
          <div>
            <DateRangePicker
              value={filter}
              onChange={({ date_from: from, date_to: to }) =>
                void navigate({
                  search: (now) => ({ ...now, from: from === 'all' ? undefined : (from ?? undefined), to: to ?? undefined }),
                  replace: true,
                })
              }
            />
          </div>
        )}
        <Tabs
          label="Survey"
          value={tab}
          onChange={(next) =>
            void navigate({ search: (now) => ({ ...now, tab: next === 'results' ? undefined : next }), replace: true })
          }
          tabs={[
            { value: 'results', label: 'Results', content: <Results survey={survey} filter={filter} /> },
            { value: 'responses', label: 'Responses', content: <Responses survey={survey} filter={filter} /> },
            { value: 'setup', label: 'Setup', content: <Setup survey={survey} /> },
          ]}
        />
      </div>
    </>
  )
}

const SCHEDULES = { once: 'Until people answer or close it', always: 'Every time the conditions fit' }

/** What the survey is set to, in words. */
function Setup({ survey }: { survey: Survey }) {
  const { team } = useCurrentProject()
  const [question, setQuestion] = useState(0)
  const draft = toDraft(survey)
  const { conditions } = draft
  const triggers = [
    ...(conditions.events?.values ?? []).map(({ name }) => name),
    ...(conditions.actions?.values ?? []).map(({ id, name }) => name ?? `Action ${id}`),
  ]
  const languages = languagesOf(draft)
  const time = (value: string | null) => (value === null ? null : formatDateTime(value, team.timezone))
  const people = draft.targeting?.groups.map(({ properties = [], rollout_percentage: percentage }) => {
    const filters = properties.map(describeFilter).join(' and ') || 'Everybody'
    return (percentage ?? 100) === 100 ? filters : `${filters}, ${percentage}% of them`
  })
  const rows: [string, ReactNode][] = [
    ['Launched', time(survey.start_date)],
    ['Stopped', time(survey.end_date)],
    ['Page address', conditions.url],
    ['Element', conditions.selector],
    ['Devices', conditions.deviceTypes?.join(', ')],
    ['After', triggers.join(' or ')],
    ['Feature flag', survey.linked_flag?.key],
    ['People', people?.join(', or ')],
    [
      'Wait period',
      conditions.seenSurveyWaitPeriodInDays ? plural(conditions.seenSurveyWaitPeriodInDays, 'day') : null,
    ],
    [
      'How often',
      draft.schedule === 'recurring'
        ? `Every ${plural(draft.iteration_frequency_days ?? 0, 'day')}, ${draft.repeat_until_stopped ? 'until stopped' : plural(draft.iteration_count ?? 0, 'time')}`
        : SCHEDULES[draft.schedule],
    ],
    ['Stops after', survey.responses_limit === null ? null : plural(survey.responses_limit, 'response')],
    [
      'Spread',
      survey.response_sampling_limit === null
        ? null
        : `${plural(survey.response_sampling_limit, 'response')} every ${plural(survey.response_sampling_interval ?? 1, survey.response_sampling_interval_type ?? 'week')}`,
    ],
    ['Languages', languages.length === 0 ? null : [draft.base_language, ...languages].map(languageName).join(', ')],
    ['Survey ID', <code key="id">{survey.id}</code>],
  ]
  return (
    <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_20rem]">
      <Panel>
        <dl className="grid gap-x-6 gap-y-3 sm:grid-cols-[10rem_minmax(0,1fr)]">
          {rows
            .filter(([, value]) => value !== null && value !== undefined && value !== '')
            .map(([name, value]) => (
              <div key={name} className="sm:col-span-2 sm:grid sm:grid-cols-subgrid">
                <dt className="text-muted">{name}</dt>
                <dd className="wrap-anywhere">{value}</dd>
              </div>
            ))}
        </dl>
      </Panel>
      <SurveyPreview survey={draft} language={null} index={question} onIndexChange={setQuestion} />
    </div>
  )
}
