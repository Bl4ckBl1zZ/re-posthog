import { useQueries, useQuery } from '@tanstack/react-query'
import { Link, linkOptions } from '@tanstack/react-router'
import { ArrowRight, MessageCircleQuestion } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { AppLink } from '@/components/app-link'
import { Banner } from '@/components/banner'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { countsQuery, surveyQuery } from '@/features/surveys/api'
import type { Survey } from '@/features/surveys/model'
import { StatusBadge } from '@/features/surveys/survey-actions'
import { formatNumber } from '@/lib/format'

import type { FeatureFlag } from './api'
import { surveyOfFlag } from './links'

interface FeedbackProps {
  surveys: readonly { id: string }[]
  title: string
  about: string
  /** Address of a new survey for the same people. */
  create: string
  /** As in "this feature flag". */
  of: string
}

/** What people say who got something, from the surveys that belong to it. */
export function Feedback({ surveys, title, about, create, of }: FeedbackProps) {
  const { team } = useCurrentProject()
  const found = useQueries({ queries: surveys.map(({ id }) => surveyQuery(team.id, id)) })
  const counts = useQuery({ ...countsQuery(team.id), enabled: surveys.length > 0 })
  const button = (
    <AppLink href={create} className="inline-flex h-8 items-center rounded-md bg-solid px-3 font-medium text-on-solid hover:bg-solid-hover">
      Create survey
    </AppLink>
  )
  if (surveys.length === 0) {
    return (
      <EmptyState icon={<MessageCircleQuestion size={20} aria-hidden />} title={title} action={button}>
        {about}
      </EmptyState>
    )
  }
  const rows = found.every((one) => one.data) ? found.map((one) => one.data as Survey) : undefined
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <div className="min-w-0 flex-1">
          <Banner>
            Showing only surveys associated with {of}.{' '}
            <Link className="inline-flex items-center gap-1 text-accent underline" to="/project/$teamId/surveys" params={{ teamId: team.id }} search={{}}>
              See all surveys <ArrowRight size={14} aria-hidden />
            </Link>
          </Banner>
        </div>
        {button}
      </div>
      <Panel flush>
        <DataTable
          label="Surveys"
          rows={rows}
          rowKey={({ id }) => id}
          error={found.find((one) => one.error)?.error ?? null}
          rowLink={({ id }) => linkOptions({ to: '/project/$teamId/surveys/$surveyId', params: { teamId: team.id, surveyId: id }, search: {} })}
          columns={[
            { id: 'name', header: 'Name', cell: ({ name }) => name },
            {
              id: 'responses',
              header: 'Responses',
              align: 'right',
              cell: ({ id }) => (counts.data ? formatNumber(counts.data[id] ?? 0) : '–'),
            },
            { id: 'created', header: 'Created', belowOnPhone: true, cell: (survey) => <TimeAgo value={survey.created_at} /> },
            { id: 'status', header: 'Status', cell: (survey) => <StatusBadge survey={survey} /> },
          ]}
        />
      </Panel>
    </div>
  )
}

export function FlagFeedback({ flag }: { flag: FeatureFlag }) {
  const { team } = useCurrentProject()
  return (
    <Feedback
      surveys={flag.surveys ?? []}
      title="Survey users with this flag enabled"
      about="Create a survey that targets users with this feature flag enabled. Responses are linked to the flag so you can review them alongside your rollout."
      create={surveyOfFlag(team.id, flag.id)}
      of="this feature flag"
    />
  )
}
