import { linkOptions } from '@tanstack/react-router'
import type { ComponentProps, ReactNode } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { type Column, DataTable } from '@/components/table'
import { formatDateTime, formatNumber } from '@/lib/format'

import type { Recording } from './api'
import { formatClock, shortUrl } from './format'

type TableProps = ComponentProps<typeof DataTable<Recording>>
interface RecordingTableProps extends Pick<TableProps, 'rows' | 'sort' | 'onSortChange' | 'more' | 'empty'> {
  label: string
  error: Error | null
  onRetry: () => void
  /** The last cell of each row. */
  action?: { header: string; cell: (recording: Recording) => ReactNode }
}

/** Ids of columns are the orders of the server. */
export function RecordingTable({ label, error, onRetry, action, ...table }: RecordingTableProps) {
  const { team } = useCurrentProject()
  const columns: Column<Recording>[] = [
    {
      id: 'person',
      header: 'Person',
      cell: (row) => <span className="font-medium wrap-anywhere">{row.distinct_id}</span>,
    },
    {
      id: 'start_time',
      header: `Start (${team.timezone})`,
      sortValue: (row) => row.start_time,
      belowOnPhone: true,
      cell: (row) => (
        <span className="inline-flex items-center gap-1.5 whitespace-nowrap tabular-nums">
          {formatDateTime(row.start_time, team.timezone)}
          {row.ongoing && <Badge tone="success">Ongoing</Badge>}
        </span>
      ),
    },
    {
      id: 'duration',
      header: 'Length',
      align: 'right',
      sortValue: (row) => row.recording_duration,
      cell: (row) => formatClock(row.recording_duration),
    },
    {
      id: 'active_seconds',
      header: 'Active',
      align: 'right',
      belowOnPhone: true,
      sortValue: (row) => row.active_seconds,
      cell: (row) => formatClock(row.active_seconds),
    },
    {
      id: 'click_count',
      header: 'Clicks',
      align: 'right',
      belowOnPhone: true,
      sortValue: (row) => row.click_count,
      cell: (row) => formatNumber(row.click_count),
    },
    {
      id: 'keypress_count',
      header: 'Keys',
      align: 'right',
      belowOnPhone: true,
      sortValue: (row) => row.keypress_count,
      cell: (row) => formatNumber(row.keypress_count),
    },
    {
      id: 'console_error_count',
      header: 'Errors',
      align: 'right',
      belowOnPhone: true,
      sortValue: (row) => row.console_error_count,
      cell: (row) =>
        row.console_error_count > 0 ? <Badge tone="danger">{formatNumber(row.console_error_count)}</Badge> : '0',
    },
    {
      id: 'page',
      header: 'First page',
      belowOnPhone: true,
      cell: (row) => (
        <span className="inline-block max-w-64 truncate align-middle" title={row.start_url ?? undefined}>
          {shortUrl(row.start_url)}
        </span>
      ),
    },
    ...(action ? [{ id: 'action', header: action.header, hideHeader: true, cell: action.cell }] : []),
  ]
  return (
    <div className="rounded-lg border border-line bg-surface">
      <DataTable
        {...table}
        label={label}
        columns={columns}
        rowKey={(row) => row.id}
        rowLink={(row) =>
          linkOptions({ to: '/project/$teamId/replay/$sessionId', params: { teamId: team.id, sessionId: row.id } })
        }
        error={error}
        onRetry={onRetry}
      />
    </div>
  )
}
