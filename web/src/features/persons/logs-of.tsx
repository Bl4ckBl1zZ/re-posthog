import { useInfiniteQuery } from '@tanstack/react-query'
import { ScrollText } from 'lucide-react'
import { useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { LinkButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { type Log, type LogsFilter, logsQuery } from '@/features/logs/api'
import { AttributeList } from '@/features/logs/attributes'
import { formatLogTime } from '@/features/logs/format'
import { LevelBadge } from '@/features/logs/level-badge'
import type { DateRange } from '@/lib/date-range'
import { useSettled } from '@/lib/use-settled'

/** The log lines of one person, by all of their distinct IDs. */
export function LogsOf({ person, name }: { person: string; name: string }) {
  const { team } = useCurrentProject()
  const [range, setRange] = useState<DateRange>({ date_from: '-24h', date_to: null })
  const [search, setSearch] = useState('')
  const term = useSettled(search.trim())
  const filter: LogsFilter = { dateRange: range, personId: person, orderBy: 'latest', ...(term && { searchTerm: term }) }
  const logs = useInfiniteQuery(logsQuery(team.id, filter))
  const columns: Column<Log>[] = [
    { id: 'time', header: 'Time', width: '13rem', cell: (log) => <span className="tabular-nums">{formatLogTime(log.timestamp, team.timezone)}</span> },
    { id: 'level', header: 'Level', width: '6rem', cell: (log) => <LevelBadge level={log.severity_text} /> },
    { id: 'service', header: 'Service', width: '10rem', belowOnPhone: true, cell: (log) => log.service_name },
    { id: 'message', header: 'Message', belowOnPhone: true, cell: (log) => <span className="line-clamp-2 font-mono text-xs wrap-anywhere">{log.body}</span> },
  ]
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-2">
        <DateRangePicker value={range} onChange={setRange} />
        <div className="mr-auto w-full sm:w-72">
          <Input type="search" aria-label="Search logs" placeholder="Search logs" value={search} onValueChange={setSearch} />
        </div>
        <LinkButton to="/project/$teamId/logs" params={{ teamId: team.id }} search={{ person, ...(range.date_from !== null && { from: range.date_from }), ...(range.date_to !== null && { to: range.date_to }) }}>
          Open in logs
        </LinkButton>
      </div>
      <div className="rounded-lg border border-line bg-surface">
        <DataTable
          label={`Logs of ${name}`}
          columns={columns}
          rows={logs.data?.pages.flatMap(({ results }) => results)}
          rowKey={({ uuid }) => uuid}
          expand={(log) => (
            <div className="p-3">
              <pre className="mb-3 font-mono text-xs whitespace-pre-wrap wrap-anywhere">{log.body}</pre>
              <div className="grid gap-3 md:grid-cols-2">
                <AttributeList title="Attributes" type="log_attribute" values={log.attributes} />
                <AttributeList title="Resource" type="log_resource_attribute" values={log.resource_attributes} />
              </div>
            </div>
          )}
          error={logs.isFetchNextPageError ? null : logs.error}
          onRetry={() => void logs.refetch()}
          more={{ hasMore: logs.hasNextPage, isLoading: logs.isFetchingNextPage, error: logs.isFetchNextPageError ? logs.error : null, load: () => void logs.fetchNextPage() }}
          empty={
            <EmptyState icon={<ScrollText size={20} aria-hidden />} title="No logs found">
              Logs belong to a person if your app sends the distinct ID with them. Try a longer time range.
            </EmptyState>
          }
        />
      </div>
    </div>
  )
}
