import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { DateRangePicker } from '@/components/date-range-picker'
import { Panel } from '@/components/page'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { type Column, DataTable } from '@/components/table'
import { formatNumber } from '@/lib/format'

import { NOT_SET } from './breakdowns'
import { rangeOf } from './search'
import { useWebState } from './use-search'

/** In the order of the columns of the answer, which has the number of sessions first. */
const GROUPS = [
  { id: 'ChannelType', label: 'Channel' },
  { id: 'ReferringDomain', label: 'Referrer' },
  { id: 'Source', label: 'UTM source' },
  { id: 'Medium', label: 'UTM medium' },
  { id: 'Campaign', label: 'UTM campaign' },
  { id: 'AdIds', label: 'Ad ids' },
  { id: 'InitialURL', label: 'Entry URL' },
] as const
type Group = (typeof GROUPS)[number]['id']
type Row = [count: number, ...values: (string | null | (string | null)[])[]]

export function AttributionPage() {
  const teamId = useTeamId()
  const { search, change } = useWebState()
  const [groupBy, setGroupBy] = useState<Group[]>(['ChannelType'])
  const dateRange = rangeOf(search)
  // Sessions have no events, persons or groups to filter by.
  const properties = (search.filters ?? []).filter(({ type }) => type === 'session')
  const ignored = (search.filters ?? []).length - properties.length
  const run = useQueryRun<Row[]>(teamId, {
    query: { kind: 'SessionAttributionExplorerQuery', groupBy, filters: { dateRange, properties }, limit: 200 },
  })
  const columns: Column<Row>[] = [
    ...GROUPS.map(({ id, label }, index): Column<Row> => ({
      id,
      header: label,
      belowOnPhone: index > 0,
      cell: (row) => {
        const value = row[index + 1]
        if (!Array.isArray(value)) return <span className="wrap-anywhere">{value === '$direct' ? 'Direct' : (value ?? NOT_SET)}</span>
        // The most common ones, when sessions are not grouped by this.
        const known = value.filter(Boolean).map((one) => (one === '$direct' ? 'Direct' : one))
        const rest = known.length - 3
        return (
          <span className="text-muted wrap-anywhere">
            {known.length === 0 ? '–' : known.slice(0, 3).join(', ')}
            {rest > 0 && ` and ${rest} more`}
          </span>
        )
      },
    })),
    { id: 'count', header: 'Sessions', align: 'right', cell: ([count]) => formatNumber(count), sortValue: ([count]) => count },
  ]
  return (
    <>
      <div className="mb-4 flex flex-wrap items-center gap-x-4 gap-y-2">
        <DateRangePicker
          value={dateRange}
          onChange={({ date_from, date_to }) => change({ from: date_from ?? undefined, to: date_to ?? undefined })}
        />
        <fieldset className="flex flex-wrap items-center gap-x-4 gap-y-2">
          <legend className="sr-only">Group by</legend>
          {GROUPS.map(({ id, label }) => (
            <Checkbox
              key={id}
              label={label}
              checked={groupBy.includes(id)}
              onChange={(on) => setGroupBy(GROUPS.map((group) => group.id).filter((other) => (other === id ? on : groupBy.includes(other))))}
            />
          ))}
        </fieldset>
      </div>
      <Panel
        title="Where sessions came from"
        description={`Sessions grouped by what is ticked. Other columns show their most common values.${ignored > 0 ? ' Filters that are not about sessions are left out here.' : ''}`}
        flush
      >
        <QueryView run={run}>
          {({ results, hasMore }) => (
            <>
              <DataTable
                label="Sessions by origin"
                columns={columns}
                rows={results}
                rowKey={(row) => JSON.stringify(row)}
                empty={<EmptyState title="No sessions in this time" />}
              />
              {hasMore && <p className="px-4 py-2 text-muted">Only the 200 most common are shown.</p>}
            </>
          )}
        </QueryView>
      </Panel>
    </>
  )
}
