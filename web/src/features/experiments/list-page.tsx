import { useQuery } from '@tanstack/react-query'
import { getRouteApi, linkOptions } from '@tanstack/react-router'
import { FlaskConical, Plus } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useCurrentProject, useTeamId } from '@/app/session'
import { LinkButton } from '@/components/button'
import { Input } from '@/components/field'
import { PageHeader } from '@/components/page'
import { Select } from '@/components/select'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { formatDate } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Experiment, experimentsQuery, type Status } from './api'
import { Holdouts } from './holdouts'
import { SharedMetrics } from './shared-metrics'
import { conclusionLabel, StatusBadge, statusLabel } from './status'

const route = getRouteApi('/signed-in/project/$teamId/experiments')

type TabName = 'experiments' | 'archived' | 'metrics' | 'holdouts'

export function ExperimentsPage() {
  const teamId = useTeamId()
  const { tab } = route.useSearch()
  const navigate = route.useNavigate()
  return (
    <>
      <PageHeader
        title="Experiments"
        description="Find out which variant of a change does better."
        actions={
          <LinkButton variant="primary" icon={<Plus size={14} aria-hidden />} to="/project/$teamId/experiments/new" params={{ teamId }}>
            New experiment
          </LinkButton>
        }
      />
      <Tabs<TabName>
        label="Experiments"
        value={tab ?? 'experiments'}
        onChange={(next) => void navigate({ search: { tab: next === 'experiments' ? undefined : next, status: undefined, search: undefined } })}
        tabs={[
          { value: 'experiments', label: 'Experiments', content: <List archived={false} /> },
          { value: 'archived', label: 'Archived', content: <List archived /> },
          { value: 'metrics', label: 'Shared metrics', content: <SharedMetrics /> },
          { value: 'holdouts', label: 'Holdouts', content: <Holdouts /> },
        ]}
      />
    </>
  )
}

const STATUSES: Status[] = ['draft', 'running', 'paused', 'exposure_frozen', 'stopped']

function List({ archived }: { archived: boolean }) {
  const { team } = useCurrentProject()
  const { status, search } = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useState(search ?? '')
  const settled = useSettled(text.trim())
  useEffect(() => {
    void navigate({ search: (before) => ({ ...before, search: settled === '' ? undefined : settled }), replace: true })
  }, [navigate, settled])
  const experiments = useQuery(experimentsQuery(team.id, { archived, status, search: settled }))
  const day = (value: string | null) => (value === null ? '–' : formatDate(value, team.timezone))
  const columns: Column<Experiment>[] = [
    {
      id: 'name',
      header: 'Name',
      sortValue: ({ name }) => name,
      cell: ({ name, feature_flag_key: key }) => (
        <span className="flex min-w-0 flex-col">
          <span className="font-medium">{name}</span>
          <span className="truncate font-mono text-xs text-muted">{key}</span>
        </span>
      ),
    },
    {
      id: 'status',
      header: 'Status',
      sortValue: (row) => STATUSES.indexOf(row.status),
      cell: (row) => (
        <span className="inline-flex items-center gap-2">
          <StatusBadge experiment={row} />
          {row.conclusion && <span className="text-muted">{conclusionLabel(row.conclusion)}</span>}
        </span>
      ),
    },
    { id: 'start', header: 'Started', belowOnPhone: true, sortValue: (row) => row.start_date, cell: (row) => day(row.start_date) },
    { id: 'end', header: 'Ended', belowOnPhone: true, sortValue: (row) => row.end_date, cell: (row) => day(row.end_date) },
    {
      id: 'creator',
      header: 'Created by',
      belowOnPhone: true,
      sortValue: ({ created_by: person }) => person?.first_name || person?.email,
      cell: ({ created_by: person }) => person?.first_name || person?.email || '–',
    },
  ]
  const isFiltered = status !== undefined || settled !== ''
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap gap-2">
        <div className="w-full sm:w-64">
          <Input type="search" aria-label="Search experiments" placeholder="Search by name or flag key" value={text} onValueChange={setText} />
        </div>
        <Select
          inline
          aria-label="Status"
          options={[{ value: 'all', label: 'Every status' }, ...STATUSES.map((value) => ({ value, label: statusLabel(value) }))]}
          value={status ?? 'all'}
          onChange={(next) =>
            void navigate({ search: (before) => ({ ...before, status: next === 'all' ? undefined : (next) }) })
          }
        />
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label={archived ? 'Archived experiments' : 'Experiments'}
          columns={columns}
          rows={experiments.data?.results}
          rowKey={(row) => row.id}
          error={experiments.error}
          onRetry={() => void experiments.refetch()}
          rowLink={({ id }) =>
            linkOptions({ to: '/project/$teamId/experiments/$experimentId', params: { teamId: team.id, experimentId: String(id) } })
          }
          empty={
            isFiltered || archived ? (
              <EmptyState title="No experiments found" />
            ) : (
              <EmptyState icon={<FlaskConical size={20} aria-hidden />} title="No experiments yet">
                Show different people different variants, and see which one does better.
              </EmptyState>
            )
          }
        />
      </div>
    </div>
  )
}
