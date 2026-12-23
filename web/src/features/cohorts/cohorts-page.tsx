import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useSearch } from '@tanstack/react-router'
import { Boxes, Ellipsis, ListChecks, Plus, RefreshCw, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { IconButton, LinkButton } from '@/components/button'
import { TextField } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Cohort, cohortsQuery, recalculateCohort } from './api'
import { DeleteCohort } from './delete-cohort'

/** How the last calculation went, in a word. */
export function State({ cohort }: { cohort: Cohort }) {
  if (cohort.is_calculating) return <Badge tone="info">Calculating</Badge>
  if (cohort.last_error_message !== null) return <Badge tone="danger">Failed</Badge>
  return <TimeAgo value={cohort.last_calculation} />
}

export function CohortsPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { search = '' } = useSearch({ from: '/signed-in/project/$teamId/cohorts' })
  const cohorts = useQuery(cohortsQuery(teamId, useSettled(search.trim())))
  const [deleting, setDeleting] = useState<Cohort | null>(null)
  const recalculate = useMutation({
    mutationFn: (id: number) => recalculateCohort(teamId, id),
    onSuccess: async () => {
      toast.success('The cohort is calculated soon')
      await queryClient.invalidateQueries({ queryKey: ['cohorts', teamId] })
    },
    onError: (error) => toast.error(error.message),
  })
  const columns: Column<Cohort>[] = [
    {
      id: 'name',
      header: 'Name',
      cell: (cohort) => (
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <Link
              to="/project/$teamId/cohorts/$cohortId"
              params={{ teamId, cohortId: String(cohort.id) }}
              className="font-medium wrap-anywhere hover:underline"
            >
              {cohort.name}
            </Link>
            {cohort.is_static && <Badge>Static</Badge>}
          </div>
          {cohort.description !== '' && <p className="truncate text-xs text-muted">{cohort.description}</p>}
        </div>
      ),
      sortValue: (cohort) => cohort.name,
    },
    {
      id: 'count',
      header: 'Persons',
      align: 'right',
      cell: (cohort) => (cohort.count === null ? '–' : formatNumber(cohort.count)),
      sortValue: (cohort) => cohort.count,
    },
    {
      id: 'calculated',
      header: 'Calculated',
      belowOnPhone: true,
      cell: (cohort) => <State cohort={cohort} />,
      sortValue: (cohort) => cohort.last_calculation,
    },
    {
      id: 'created_by',
      header: 'Created by',
      belowOnPhone: true,
      cell: (cohort) => cohort.created_by?.first_name || cohort.created_by?.email || '–',
      sortValue: (cohort) => cohort.created_by?.first_name ?? cohort.created_by?.email,
    },
    {
      id: 'more',
      header: 'More',
      hideHeader: true,
      align: 'right',
      width: '3rem',
      cell: (cohort) => (
        <Menu
          align="end"
          trigger={<IconButton label={`More for ${cohort.name}`} icon={<Ellipsis size={16} aria-hidden />} />}
        >
          <MenuItem icon={<RefreshCw size={14} aria-hidden />} onSelect={() => recalculate.mutate(cohort.id)}>
            Calculate now
          </MenuItem>
          <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={() => setDeleting(cohort)}>
            Delete
          </MenuItem>
        </Menu>
      ),
    },
  ]
  return (
    <>
      <PageHeader
        title="Cohorts"
        description="Groups of persons, for filters, insights and feature flags."
        actions={
          <>
            <LinkButton
              icon={<ListChecks size={14} aria-hidden />}
              to="/project/$teamId/cohorts/new"
              params={{ teamId }}
              search={{ type: 'static' }}
            >
              Upload a list
            </LinkButton>
            <LinkButton
              variant="primary"
              icon={<Plus size={14} aria-hidden />}
              to="/project/$teamId/cohorts/new"
              params={{ teamId }}
            >
              New cohort
            </LinkButton>
          </>
        }
      />
      <div className="mb-3 sm:max-w-72">
        <TextField
          label="Search cohorts"
          hideLabel
          type="search"
          placeholder="Search cohorts"
          value={search}
          onValueChange={(text) =>
            void navigate({
              to: '/project/$teamId/cohorts',
              params: { teamId },
              search: { search: text === '' ? undefined : text },
              replace: true,
            })
          }
        />
      </div>
      <Panel flush>
        <DataTable
          label="Cohorts"
          columns={columns}
          rows={cohorts.data?.results}
          rowKey={(cohort) => cohort.id}
          error={cohorts.error}
          onRetry={() => void cohorts.refetch()}
          empty={
            search === '' ? (
              <EmptyState icon={<Boxes size={20} aria-hidden />} title="No cohorts yet">
                Group persons by what they are and what they do, or upload a list of them.
              </EmptyState>
            ) : (
              <EmptyState title="Nothing found">No cohort has this in its name or description.</EmptyState>
            )
          }
        />
      </Panel>
      <DeleteCohort cohort={deleting} onClose={() => setDeleting(null)} />
    </>
  )
}
