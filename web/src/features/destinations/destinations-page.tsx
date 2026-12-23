import { useQuery } from '@tanstack/react-query'
import { linkOptions, useNavigate, useSearch } from '@tanstack/react-router'
import { Plus, Send } from 'lucide-react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { LinkButton } from '@/components/button'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { formatNumber } from '@/lib/format'

import { type BatchExport, type Destination, destinationsQuery, exportsQuery, templatesQuery } from './api'

export function StateBadge({
  enabled,
  disabled_reason: reason,
  moved_note: moved,
}: Pick<Destination, 'enabled' | 'disabled_reason' | 'moved_note'>) {
  if (enabled) return <Badge tone="success">On</Badge>
  if (moved !== null) return <Badge tone="warning">Moved, off</Badge>
  return reason === null ? <Badge>Off</Badge> : <Badge tone="danger">Switched off</Badge>
}

export function DestinationsPage() {
  const teamId = useTeamId()
  const { tab = 'events' } = useSearch({ from: '/signed-in/project/$teamId/destinations' })
  const navigate = useNavigate()
  const isEvents = tab === 'events'
  return (
    <>
      <PageHeader
        title="Destinations"
        description="Send events to other services as they come in, or as files to your own storage."
        actions={
          <LinkButton
            variant="primary"
            icon={<Plus size={14} aria-hidden />}
            to={isEvents ? '/project/$teamId/destinations/new' : '/project/$teamId/batch_exports/new'}
            params={{ teamId }}
          >
            {isEvents ? 'New destination' : 'New export'}
          </LinkButton>
        }
      />
      <Tabs
        label="Kind of destination"
        value={tab}
        onChange={(next) =>
          void navigate({
            to: '/project/$teamId/destinations',
            params: { teamId },
            search: { tab: next === 'events' ? undefined : next },
          })
        }
        tabs={[
          { value: 'events', label: 'Single events', content: <DestinationList /> },
          { value: 'exports', label: 'Batch exports', content: <ExportList /> },
        ]}
      />
    </>
  )
}

function DestinationList() {
  const teamId = useTeamId()
  const list = useQuery(destinationsQuery(teamId))
  const templates = useQuery(templatesQuery(teamId))
  const kind = (id: string) => templates.data?.find((template) => template.id === id)?.name ?? id
  return (
    <Panel flush>
      <DataTable<Destination>
        label="Destinations"
        rows={list.data}
        rowKey={(row) => row.id}
        error={list.error}
        onRetry={() => void list.refetch()}
        defaultSort={{ column: 'name', descending: false }}
        rowLink={(row) =>
          linkOptions({
            to: '/project/$teamId/destinations/$destinationId',
            params: { teamId, destinationId: row.id },
            search: { tab: undefined, status: undefined },
          })
        }
        empty={
          <EmptyState icon={<Send size={20} aria-hidden />} title="No destinations yet">
            Send events to a webhook, Slack, Discord, Teams, e-mail and more.
          </EmptyState>
        }
        columns={[
          { id: 'name', header: 'Name', cell: (row) => row.name, sortValue: (row) => row.name },
          {
            id: 'kind',
            header: 'Kind',
            cell: (row) => kind(row.template_id),
            sortValue: (row) => kind(row.template_id),
            belowOnPhone: true,
          },
          { id: 'state', header: 'State', cell: (row) => <StateBadge {...row} />, sortValue: (row) => Number(row.enabled) },
          {
            id: 'sent',
            header: 'Sent in 24 h',
            align: 'right',
            cell: (row) => formatNumber(row.last_day.sent),
            sortValue: (row) => row.last_day.sent,
            belowOnPhone: true,
          },
          {
            id: 'failed',
            header: 'Failed in 24 h',
            align: 'right',
            cell: (row) =>
              row.last_day.failed === 0 ? '0' : <span className="text-danger">{formatNumber(row.last_day.failed)}</span>,
            sortValue: (row) => row.last_day.failed,
            belowOnPhone: true,
          },
          {
            id: 'pending',
            header: 'Waiting',
            align: 'right',
            cell: (row) => formatNumber(row.last_day.pending),
            sortValue: (row) => row.last_day.pending,
            belowOnPhone: true,
          },
        ]}
      />
    </Panel>
  )
}

const RUN_TONE = { waiting: 'info', running: 'info', done: 'success', failed: 'danger' } as const
export const RUN_LABEL = { waiting: 'Waiting', running: 'Running', done: 'Done', failed: 'Failed' } as const

export function RunBadge({ status }: { status: keyof typeof RUN_TONE }) {
  return <Badge tone={RUN_TONE[status]}>{RUN_LABEL[status]}</Badge>
}

function ExportList() {
  const teamId = useTeamId()
  const list = useQuery(exportsQuery(teamId))
  return (
    <Panel flush>
      <DataTable<BatchExport>
        label="Batch exports"
        rows={list.data}
        rowKey={(row) => row.id}
        error={list.error}
        onRetry={() => void list.refetch()}
        defaultSort={{ column: 'name', descending: false }}
        rowLink={(row) =>
          linkOptions({
            to: '/project/$teamId/batch_exports/$exportId',
            params: { teamId, exportId: row.id },
          })
        }
        empty={
          <EmptyState icon={<Send size={20} aria-hidden />} title="No exports yet">
            Write all events of each hour or day to a file in S3, as Parquet or JSON lines.
          </EmptyState>
        }
        columns={[
          { id: 'name', header: 'Name', cell: (row) => row.name, sortValue: (row) => row.name },
          { id: 'bucket', header: 'Bucket', cell: (row) => row.bucket, sortValue: (row) => row.bucket, belowOnPhone: true },
          {
            id: 'interval',
            header: 'Every',
            cell: (row) => (row.interval === 'hour' ? 'Hour' : 'Day'),
            sortValue: (row) => row.interval,
            belowOnPhone: true,
          },
          { id: 'state', header: 'State', cell: (row) => <StateBadge {...row} />, sortValue: (row) => Number(row.enabled) },
          {
            id: 'last',
            header: 'Last file',
            cell: (row) =>
              row.last_run === null ? (
                <span className="text-muted">None yet</span>
              ) : (
                <span className="inline-flex items-center gap-2">
                  <RunBadge status={row.last_run.status} />
                  <TimeAgo value={row.last_run.finished_at ?? row.last_run.created_at} />
                </span>
              ),
            sortValue: (row) => row.last_run?.created_at,
            belowOnPhone: true,
          },
        ]}
      />
    </Panel>
  )
}
