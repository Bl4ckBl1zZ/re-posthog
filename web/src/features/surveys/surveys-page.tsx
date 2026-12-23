import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { Ellipsis, MessageCircleQuestion, Plus } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { countsQuery, surveysOnQuery, surveysQuery, turnSurveysOn } from './api'
import { statusOf, type Survey } from './model'
import { StatusBadge, SurveyMenu } from './survey-actions'

const route = getRouteApi('/signed-in/project/$teamId/surveys')
const TYPES = { popover: 'Pop-up', widget: 'Feedback button', api: 'API', external_survey: 'Page of its own' }

export function SurveysPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  const tab = search.tab ?? 'active'
  useEffect(() => {
    void navigate({ search: (now) => ({ ...now, search: settled || undefined }), replace: true })
  }, [navigate, settled])
  return (
    <>
      <PageHeader
        title="Surveys"
        description="Ask people questions while they use your product."
        actions={
          <LinkButton to="/project/$teamId/surveys/new" params={{ teamId: team.id }} variant="primary" icon={<Plus size={16} aria-hidden />}>
            New survey
          </LinkButton>
        }
      />
      <div className="flex flex-col gap-4">
        <TurnOn />
        <div className="w-full sm:max-w-72">
          <Input type="search" aria-label="Search surveys" placeholder="Search surveys" value={text} onValueChange={setText} />
        </div>
        <Tabs
          label="Surveys"
          value={tab}
          onChange={(next) =>
            void navigate({ search: (now) => ({ ...now, tab: next === 'archived' ? next : undefined }), replace: true })
          }
          tabs={[
            { value: 'active', label: 'Active', content: <SurveyTable search={settled} archived={false} /> },
            { value: 'archived', label: 'Archived', content: <SurveyTable search={settled} archived /> },
          ]}
        />
      </div>
    </>
  )
}

/** Without this setting, posthog-js never asks for surveys. */
export function TurnOn() {
  const { team, isProjectAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const isOn = useQuery(surveysOnQuery(team.id))
  const turnOn = useMutation({
    mutationFn: () => turnSurveysOn(team.id),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: surveysOnQuery(team.id).queryKey })
      toast.success('Surveys are on')
    },
    onError: (error: Error) => toast.error('Surveys could not be turned on', error.message),
  })
  if (isOn.data !== false) return null
  return (
    <Banner tone="warning">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span>
          Surveys are off for this project, so nobody sees them.
          {!isProjectAdmin && ' An admin of the project can turn them on.'}
        </span>
        {isProjectAdmin && (
          <Button size="sm" loading={turnOn.isPending} onClick={() => turnOn.mutate()}>
            Turn on surveys
          </Button>
        )}
      </div>
    </Banner>
  )
}

function SurveyTable({ search, archived }: { search: string; archived: boolean }) {
  const { team } = useCurrentProject()
  const surveys = useQuery(surveysQuery(team.id, search, archived))
  const counts = useQuery(countsQuery(team.id))
  const columns: Column<Survey>[] = [
    { id: 'name', header: 'Name', cell: (row) => <span className="font-medium">{row.name}</span>, sortValue: (row) => row.name },
    {
      id: 'status',
      header: 'Status',
      cell: (row) => <StatusBadge survey={row} />,
      sortValue: (row) => ['running', 'draft', 'complete'].indexOf(statusOf(row)),
    },
    { id: 'type', header: 'Shown as', cell: (row) => TYPES[row.type], sortValue: (row) => TYPES[row.type], belowOnPhone: true },
    {
      id: 'responses',
      header: 'Responses',
      belowOnPhone: true,
      align: 'right',
      cell: (row) => (counts.data ? formatNumber(counts.data[row.id] ?? 0) : '–'),
      sortValue: (row) => counts.data?.[row.id] ?? 0,
    },
    {
      id: 'created',
      header: 'Created',
      cell: (row) => <TimeAgo value={row.created_at} />,
      sortValue: (row) => row.created_at,
      belowOnPhone: true,
    },
    {
      id: 'actions',
      header: 'Actions',
      hideHeader: true,
      align: 'right',
      cell: (row) => (
        <SurveyMenu
          survey={row}
          trigger={<IconButton label={`Actions for ${row.name}`} icon={<Ellipsis size={16} aria-hidden />} />}
        />
      ),
    },
  ]
  return (
    <Panel flush>
      <DataTable
        label="Surveys"
        columns={columns}
        rows={surveys.data}
        rowKey={(row) => row.id}
        error={surveys.error}
        onRetry={() => void surveys.refetch()}
        rowLink={(row) => linkOptions({ to: '/project/$teamId/surveys/$surveyId', params: { teamId: team.id, surveyId: row.id } })}
        empty={
          <EmptyState icon={<MessageCircleQuestion size={20} aria-hidden />} title={search || archived ? 'No surveys found' : 'No surveys yet'}>
            {!search && !archived && 'Make one from a template, and launch it when it is ready.'}
          </EmptyState>
        }
      />
    </Panel>
  )
}
