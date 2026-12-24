import { useQuery } from '@tanstack/react-query'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { MessageCircleQuestion, Plus } from 'lucide-react'
import { lazy, Suspense, useEffect, useRef, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { Kbd } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState, LoadingState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { History } from '@/features/discussion'
import { useAssignees } from '@/features/errors/parts'
import { useWayBack } from '@/features/errors/way-back'
import { formatNumber } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'
import { useSettled } from '@/lib/use-settled'

import { countsQuery, filteredSurveysQuery } from './api'
import { QUESTION_TYPES, statusOf, type Survey, type SurveyType, TYPES } from './model'
import { Notifications } from './notifications'
import { type ListSearch, type ListTab, WAY_BACK } from './routes'
import { StatusBadge, useRowMenu, useSurveyQuestions } from './survey-actions'
import { TurnOn } from './turn-on'

const SurveySettings = lazy(async () => ({ default: (await import('./settings')).SurveySettings }))

const route = getRouteApi('/signed-in/project/$teamId/surveys')

const KEPT: (keyof ListSearch)[] = ['type', 'status', 'created_by']

const TYPE_OPTIONS = [{ value: '' as const, label: 'Any mode' }, ...(Object.keys(TYPES) as SurveyType[]).map((value) => ({ value, label: TYPES[value] }))]
const STATUS_OPTIONS = [
  { value: '' as const, label: 'Any status' },
  { value: 'draft' as const, label: 'Draft' },
  { value: 'running' as const, label: 'Running' },
  { value: 'complete' as const, label: 'Complete' },
]

export function SurveysPage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const tab = search.tab ?? 'active'
  useListMemory({
    key: 'surveys',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: KEPT,
  })
  useWayBack(WAY_BACK, search)
  useShortcut('mod+n', 'New survey', () => void navigate({ to: '/project/$teamId/surveys/new', params: { teamId: team.id } }), { group: 'Surveys' })
  const open = (next: ListTab) => void navigate({ search: (now) => ({ ...now, tab: next === 'active' ? undefined : next }), replace: true })
  return (
    <>
      <SceneHeader
        name="Surveys"
        description="Ask people questions while they use your product, or on a page of its own."
        actions={
          <LinkButton to="/project/$teamId/surveys/new" params={{ teamId: team.id }} variant="primary" icon={<Plus size={16} aria-hidden />}>
            New survey
          </LinkButton>
        }
      />
      <div className="flex flex-col gap-4">
        <TurnOn />
        <Tabs
          label="Surveys"
          value={tab}
          onChange={open}
          tabs={[
            { value: 'active', label: 'Active', content: <SurveyTable archived={false} /> },
            { value: 'archived', label: 'Archived', content: <SurveyTable archived /> },
            { value: 'notifications', label: 'Notifications', content: <Notifications /> },
            { value: 'history', label: 'History', content: <History scope="Survey" /> },
            {
              value: 'settings',
              label: 'Settings',
              content: (
                <Suspense fallback={<LoadingState />}>
                  <SurveySettings />
                </Suspense>
              ),
            },
          ]}
        />
      </div>
    </>
  )
}

/** The kind of the only question, or that there are several. */
function questionType({ questions }: Survey): string {
  const [first, ...others] = questions ?? []
  if (!first) return '–'
  return others.length > 0 ? 'Multiple' : (QUESTION_TYPES.find(({ value }) => value === first.type)?.label ?? first.type)
}

function SurveyTable({ archived }: { archived: boolean }) {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { options } = useAssignees()
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  const frame = useRef<HTMLDivElement>(null)
  const { ask, dialogs } = useSurveyQuestions()
  const rowMenu = useRowMenu(ask)
  const change = (next: ListSearch) => void navigate({ search: (now) => ({ ...now, ...next }), replace: true })
  useEffect(() => {
    void navigate({ search: (now) => ({ ...now, search: settled || undefined }), replace: true })
  }, [navigate, settled])
  useShortcut('mod+f', 'Search surveys', () => frame.current?.querySelector('input')?.focus(), { group: 'Surveys' })

  const surveys = useQuery(
    filteredSurveysQuery(team.id, { search: settled, archived, type: search.type, status: search.status, created_by: search.created_by }),
  )
  const counts = useQuery(countsQuery(team.id))
  const columns: Column<Survey>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: (row) => (
        <span className="flex flex-col">
          <span className="font-medium">{row.name}</span>
          {row.description && <span className="line-clamp-1 text-xs font-normal text-muted">{row.description}</span>}
        </span>
      ),
      sortValue: (row) => row.name,
    },
    {
      id: 'responses',
      header: 'Responses',
      belowOnPhone: true,
      align: 'right',
      cell: (row) => (counts.data ? formatNumber(counts.data[row.id] ?? 0) : '–'),
      sortValue: (row) => counts.data?.[row.id] ?? 0,
    },
    { id: 'type', header: 'Mode', cell: (row) => TYPES[row.type], sortValue: (row) => TYPES[row.type], belowOnPhone: true },
    { id: 'question', header: 'Question type', cell: questionType, sortValue: questionType, belowOnPhone: true },
    {
      id: 'created_by',
      header: 'Created by',
      cell: (row) => (row.created_by ? row.created_by.first_name || row.created_by.email : '–'),
      sortValue: (row) => row.created_by?.first_name ?? null,
      belowOnPhone: true,
    },
    { id: 'created', header: 'Created', cell: (row) => <TimeAgo value={row.created_at} />, sortValue: (row) => row.created_at, belowOnPhone: true },
    {
      id: 'status',
      header: 'Status',
      cell: (row) => <StatusBadge survey={row} />,
      sortValue: (row) => ['running', 'draft', 'complete'].indexOf(statusOf(row)),
    },
  ]
  const isFiltered = [search.search, search.type, search.status, search.created_by].some((one) => one !== undefined)
  return (
    <div className="flex flex-col gap-3">
      <div role="group" aria-label="Filters" className="flex flex-wrap items-center gap-2">
        <div ref={frame} className="relative w-full sm:max-w-72">
          <Input type="search" aria-label="Search surveys" placeholder="Search surveys" value={text} onValueChange={setText} />
        </div>
        <span className="flex-1" />
        <Select inline aria-label="Mode" options={TYPE_OPTIONS} value={search.type ?? ''} onChange={(type) => change({ type: type || undefined })} />
        <Select inline aria-label="Status" options={STATUS_OPTIONS} value={search.status ?? ''} onChange={(status) => change({ status: status || undefined })} />
        <Select
          inline
          aria-label="Created by"
          options={[{ value: '', label: 'Created by anybody' }, ...options]}
          value={search.created_by ?? ''}
          onChange={(created_by) => change({ created_by: created_by || undefined })}
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label="Surveys"
          columns={columns}
          rows={surveys.data}
          rowKey={(row) => row.id}
          error={surveys.error}
          onRetry={() => void surveys.refetch()}
          defaultSort={{ column: 'created', descending: true }}
          rowLink={(row) => linkOptions({ to: '/project/$teamId/surveys/$surveyId', params: { teamId: team.id, surveyId: row.id } })}
          rowMenu={rowMenu}
          empty={
            <EmptyState
              icon={<MessageCircleQuestion size={20} aria-hidden />}
              title={isFiltered || archived ? 'No surveys found' : 'No surveys yet'}
              {...(!isFiltered &&
                !archived && {
                  action: (
                    <LinkButton to="/project/$teamId/surveys/new" params={{ teamId: team.id }}>
                      New survey
                    </LinkButton>
                  ),
                })}
            >
              {isFiltered ? (
                'Take filters away to see more.'
              ) : archived ? (
                'Surveys that you archive are kept here with their responses.'
              ) : (
                <>
                  Make one from a template, and launch it when it is ready. <Kbd>N</Kbd> with Ctrl or Cmd does the same.
                </>
              )}
            </EmptyState>
          }
        />
      </div>
      {dialogs}
    </div>
  )
}
