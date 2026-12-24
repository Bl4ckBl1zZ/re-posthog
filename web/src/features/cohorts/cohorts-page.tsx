import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { Boxes, CirclePlay, Download, LoaderCircle, Pencil, Plus, RefreshCw, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Author } from '@/components/author'
import { Badge } from '@/components/badge'
import { LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { Tooltip } from '@/components/tooltip'
import { authorName } from '@/features/definitions/api'
import { AuthorSelect, isBy } from '@/features/definitions/author-select'
import { TableBox } from '@/features/definitions/section'
import { useSearchText } from '@/lib/search-text'
import { PeopleTabs } from '@/features/persons/people-tabs'
import { formatNumber } from '@/lib/format'
import { useListMemory } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'

import { type Cohort, cohortsQuery, recalculateCohort } from './api'
import { DeleteCohort } from './delete-cohort'
import { exportMembers, recordingsOf } from './links'

const route = getRouteApi('/signed-in/project/$teamId/cohorts')
const SEARCH = 'cohort-search'
const TYPES = [
  { value: 'all', label: 'All' },
  { value: 'static', label: 'Static' },
  { value: 'dynamic', label: 'Dynamic' },
] as const

function LastCalculated({ cohort }: { cohort: Cohort }) {
  if (cohort.is_static) return 'N/A'
  if (cohort.is_calculating) {
    return (
      <span className="inline-flex items-center gap-1.5">
        in progress
        <LoaderCircle size={14} className="animate-spin text-muted" aria-hidden />
      </span>
    )
  }
  if (cohort.last_error_message !== null) {
    return (
      <Tooltip content={cohort.last_error_message}>
        <span tabIndex={0} className="rounded-sm">
          <Badge tone="danger">Failed</Badge>
        </span>
      </Tooltip>
    )
  }
  return <TimeAgo value={cohort.last_calculation} />
}

export function CohortsPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const { search: text, type, by = [] } = search
  const change = (next: Partial<typeof search>) => void navigate({ search: (before) => ({ ...before, ...next }), replace: true })
  const [typed, setTyped] = useSearchText(text, (next) => change({ search: next }))
  useListMemory({
    key: 'cohorts',
    search,
    navigate: (next) => void navigate({ search: next, replace: true }),
    keep: ['search', 'type', 'by'],
  })
  useShortcut('mod+alt+n', 'New cohort', () => void navigate({ to: '/project/$teamId/cohorts/new', params: { teamId } }))
  useShortcut('mod+alt+f', 'Search', () => document.getElementById(SEARCH)?.focus())

  const cohorts = useQuery(cohortsQuery(teamId, text ?? ''))
  const all = cohorts.data?.results
  const rows = all?.filter((cohort) => isBy(by, cohort) && (type === undefined || cohort.is_static === (type === 'static')))
  const [deleting, setDeleting] = useState<Cohort | null>(null)
  const recalculate = useMutation({
    mutationFn: (id: number) => recalculateCohort(teamId, id),
    onSuccess: async () => {
      toast.success('The cohort is calculated soon')
      await client.invalidateQueries({ queryKey: ['cohorts', teamId] })
    },
    onError: (error) => toast.error(error.message),
  })
  const columns: Column<Cohort>[] = [
    {
      id: 'name',
      header: 'Name',
      width: '30%',
      cell: (cohort) => (
        <div className="min-w-0">
          <Link
            to="/project/$teamId/cohorts/$cohortId"
            params={{ teamId, cohortId: String(cohort.id) }}
            className="rounded-sm font-medium wrap-anywhere hover:underline"
          >
            {cohort.name || 'Untitled'}
          </Link>
          {cohort.description !== '' && <p className="line-clamp-2 text-xs text-muted">{cohort.description}</p>}
        </div>
      ),
      sortValue: (cohort) => cohort.name,
    },
    {
      id: 'count',
      header: 'Users in cohort',
      align: 'right',
      cell: (cohort) => (cohort.count === null ? '–' : formatNumber(cohort.count)),
      sortValue: (cohort) => cohort.count,
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      cell: (cohort) => <Author of={cohort.created_by} />,
      sortValue: (cohort) => authorName(cohort.created_by),
    },
    {
      id: 'created_at',
      header: 'Created',
      align: 'right',
      belowOnPhone: true,
      cell: (cohort) => <TimeAgo value={cohort.created_at} />,
      sortValue: (cohort) => cohort.created_at,
    },
    {
      id: 'calculated',
      header: 'Last calculated',
      belowOnPhone: true,
      cell: (cohort) => <LastCalculated cohort={cohort} />,
      sortValue: (cohort) => (cohort.is_static ? null : cohort.last_calculation),
    },
  ]
  const isFiltered = text !== undefined || type !== undefined || by.length > 0
  return (
    <>
      <PeopleTabs teamId={teamId} />
      <SceneHeader
        name="Cohorts"
        description="A catalog of identified persons and your created cohorts."
        canEdit={false}
        icon={<Boxes size={20} aria-hidden />}
        actions={
          <LinkButton size="sm" variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/cohorts/new" params={{ teamId }}>
            New cohort
          </LinkButton>
        }
      />
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div className="w-full sm:w-60">
          <Input id={SEARCH} type="search" aria-label="Search for cohorts" placeholder="Search for cohorts" value={typed} onValueChange={setTyped} />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <strong aria-hidden>Type</strong>
          <Select inline aria-label="Type" options={TYPES} value={type ?? 'all'} onChange={(next) => change({ type: next === 'all' ? undefined : next })} />
          <strong aria-hidden>Created by</strong>
          <AuthorSelect rows={all} value={by} onChange={(next) => change({ by: next.length > 0 ? next : undefined })} />
        </div>
      </div>
      <TableBox>
        <DataTable
          label="Cohorts"
          columns={columns}
          rows={rows}
          rowKey={(cohort) => cohort.id}
          rowMenu={(cohort) => [
            {
              label: 'Edit',
              icon: <Pencil size={14} aria-hidden />,
              link: { to: '/project/$teamId/cohorts/$cohortId', params: { teamId, cohortId: String(cohort.id) } },
            },
            {
              label: 'View session recordings',
              icon: <CirclePlay size={14} aria-hidden />,
              link: { to: '/project/$teamId/replay', params: { teamId }, search: recordingsOf(cohort.id) },
            },
            {
              label: 'Export important columns for users',
              icon: <Download size={14} aria-hidden />,
              onSelect: () => exportMembers(teamId, cohort.id, 'important'),
            },
            {
              label: 'Export all columns for users',
              icon: <Download size={14} aria-hidden />,
              onSelect: () => exportMembers(teamId, cohort.id, 'all'),
            },
            !cohort.is_static && {
              label: 'Calculate now',
              icon: <RefreshCw size={14} aria-hidden />,
              onSelect: () => recalculate.mutate(cohort.id),
            },
            {
              label: 'Delete cohort',
              icon: <Trash2 size={14} aria-hidden />,
              danger: true,
              separator: true,
              onSelect: () => setDeleting(cohort),
            },
          ]}
          error={cohorts.error}
          onRetry={() => void cohorts.refetch()}
          empty={
            <EmptyState
              icon={<Boxes size={20} aria-hidden />}
              title={isFiltered ? 'Nothing found' : 'No cohorts yet'}
              {...(!isFiltered && {
                action: (
                  <LinkButton to="/project/$teamId/cohorts/new" params={{ teamId }}>
                    New cohort
                  </LinkButton>
                ),
              })}
            >
              {isFiltered ? 'No cohort fits this search and these filters.' : 'Group persons by what they are and what they do, or upload a list of them.'}
            </EmptyState>
          }
        />
      </TableBox>
      <DeleteCohort cohort={deleting} onClose={() => setDeleting(null)} />
    </>
  )
}
