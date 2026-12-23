import { useQuery } from '@tanstack/react-query'
import { Search } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { IconButton } from '@/components/button'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'

import { type AttributeFilter, type LogsFilter, type Pattern, patternsQuery } from './api'
import { formatLogTime } from './format'

const count = (value: number, sampled: boolean) => `${sampled ? '~' : ''}${value.toLocaleString('en-US')}`

/** Logs that say the same with other numbers, ids and times in them. */
export function Patterns({ filter, onPick }: { filter: LogsFilter; onPick: (filter: AttributeFilter) => void }) {
  const { team } = useCurrentProject()
  const found = useQuery(patternsQuery(team.id, filter))
  const sampled = found.data?.sampled ?? false
  const columns: Column<Pattern>[] = [
    { id: 'count', header: 'Logs', width: '7rem', cell: (one) => count(one.estimated_count, sampled) },
    { id: 'share', header: 'Share', width: '5rem', cell: (one) => `${one.volume_share_pct.toFixed(1)}%` },
    { id: 'errors', header: 'Errors', width: '6rem', cell: (one) => count(one.estimated_error_count, sampled) },
    {
      id: 'pattern',
      header: 'Pattern',
      width: '44rem',
      cell: (one) => (
        <span className="flex items-center gap-1">
          {one.match_regex !== null && (
            <IconButton
              label={`Show logs like ${one.pattern}`}
              icon={<Search size={14} aria-hidden />}
              onClick={() =>
                onPick({ key: 'message', type: 'log', operator: 'regex', value: [one.match_regex ?? ''] })
              }
            />
          )}
          <span className="truncate font-mono text-xs">{one.pattern}</span>
        </span>
      ),
    },
    { id: 'services', header: 'Services', width: '12rem', cell: (one) => one.services.join(', ') },
    { id: 'last', header: 'Last seen', width: '12.5rem', cell: (one) => formatLogTime(one.last_seen, team.timezone) },
  ]
  return (
    <>
      {sampled && (
        <p className="px-3 py-2 text-muted">
          From {found.data?.scanned_count.toLocaleString('en-US')} of {found.data?.total_count.toLocaleString('en-US')} logs, so
          the numbers are estimates.
        </p>
      )}
      <DataTable
        label="Patterns"
        columns={columns}
        rows={found.data?.patterns}
        rowKey={(one) => one.pattern}
        height="calc(100dvh - 24rem)"
        error={found.error}
        onRetry={() => void found.refetch()}
        empty={<EmptyState title="No logs match">Choose a longer time or fewer filters.</EmptyState>}
      />
    </>
  )
}
