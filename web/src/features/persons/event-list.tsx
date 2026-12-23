import { useState } from 'react'

import { type QueryNode, useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { DateRangePicker } from '@/components/date-range-picker'
import { EventPicker } from '@/components/series/event-picker'
import { QueryView } from '@/components/query-view'
import { SidePanel } from '@/components/side-panel'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import type { DateRange } from '@/lib/date-range'
import { formatDateTime } from '@/lib/format'

const STEP = 100
const MOST = 1000

type Row = [
  uuid: string,
  event: string,
  timestamp: string,
  distinctId: string,
  url: string | null,
  properties: string | Record<string, unknown>,
]

/** The last events, narrowed down by `scope`: fields of an `EventsQuery` such as `personId`. */
export function EventList({ label, scope }: { label: string; scope: Partial<QueryNode> }) {
  const { team } = useCurrentProject()
  const [range, setRange] = useState<DateRange>({ date_from: '-30d', date_to: null })
  const [event, setEvent] = useState<string | null>(null)
  const [limit, setLimit] = useState(STEP)
  const [selected, setSelected] = useState<Row | null>(null)
  const query: QueryNode = {
    kind: 'EventsQuery',
    select: ['uuid', 'event', 'timestamp', 'distinct_id', 'properties.$current_url', 'properties'],
    orderBy: ['timestamp DESC'],
    after: range.date_from ?? 'all',
    ...(range.date_to !== null && { before: range.date_to }),
    ...(event !== null && { event }),
    limit,
    ...scope,
  }
  const run = useQueryRun<Row[]>(team.id, { query })
  const columns: Column<Row>[] = [
    {
      id: 'event',
      header: 'Event',
      cell: (row) => (
        <button
          type="button"
          onClick={() => setSelected(row)}
          className="max-w-full truncate rounded-sm text-left font-medium text-accent hover:underline"
        >
          {row[1]}
        </button>
      ),
    },
    {
      id: 'time',
      header: `Time (${team.timezone})`,
      belowOnPhone: true,
      cell: (row) => <span className="whitespace-nowrap tabular-nums">{formatDateTime(row[2], team.timezone)}</span>,
    },
    { id: 'url', header: 'Page', belowOnPhone: true, cell: (row) => <span className="wrap-anywhere">{row[4]}</span> },
    {
      id: 'id',
      header: 'Distinct ID',
      belowOnPhone: true,
      cell: (row) => <span title={row[3]} className="font-mono text-xs wrap-anywhere sm:block sm:max-w-72 sm:truncate">{row[3]}</span>,
    },
  ]
  const properties = selected?.[5]
  const shown = typeof properties === 'string' ? (JSON.parse(properties) as unknown) : properties
  return (
    <section aria-label={label} className="rounded-lg border border-line bg-surface">
      <div className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-3">
        <DateRangePicker
          value={range}
          onChange={(next) => {
            setRange(next)
            setLimit(STEP)
          }}
        />
        <div className="w-full sm:w-64">
          <EventPicker
            teamId={team.id}
            value={{ type: 'event', event }}
            onChange={(entity) => {
              if (entity.type === 'event') setEvent(entity.event)
              setLimit(STEP)
            }}
            onlyEvents
            aria-label="Event"
          />
        </div>
      </div>
      <QueryView run={run}>
        {({ results, hasMore }) => (
          <>
            <DataTable
              label={label}
              columns={columns}
              rows={results}
              rowKey={(row) => row[0]}
              selectedKey={selected?.[0] ?? null}
              empty={<EmptyState title="No events">Nothing in this time range. Pick a longer one to look further back.</EmptyState>}
            />
            {hasMore && (
              <div className="flex items-center gap-3 border-t border-line px-4 py-2 text-xs text-muted">
                <span>The last {results.length} events</span>
                {limit < MOST ? (
                  <Button size="sm" loading={run.isRunning} onClick={() => setLimit(Math.min(MOST, limit * 3))}>
                    Load more
                  </Button>
                ) : (
                  <span>Pick an earlier time range to see more.</span>
                )}
              </div>
            )}
          </>
        )}
      </QueryView>
      <SidePanel
        open={selected !== null}
        onClose={() => setSelected(null)}
        title={selected?.[1] ?? ''}
        description={selected && formatDateTime(selected[2], team.timezone)}
        contentKey={selected?.[0] ?? ''}
      >
        <CodeBlock code={JSON.stringify(shown, null, 2)} label="Properties" />
      </SidePanel>
    </section>
  )
}
