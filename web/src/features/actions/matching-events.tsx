import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { Button } from '@/components/button'
import { Panel } from '@/components/page'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { formatNumber } from '@/lib/format'

import { type ActionStep, type MatchingEvent, previewQuery } from './api'

const columns: Column<MatchingEvent>[] = [
  {
    id: 'event',
    header: 'Event',
    cell: ({ event, text }) => (
      <span className="wrap-anywhere">
        {event}
        {text !== null && <span className="text-muted"> "{text}"</span>}
      </span>
    ),
  },
  {
    id: 'distinct_id',
    header: 'Distinct ID',
    belowOnPhone: true,
    cell: (row) => <span className="font-mono text-xs wrap-anywhere">{row.distinct_id}</span>,
  },
  { id: 'url', header: 'URL', belowOnPhone: true, cell: (row) => <span className="wrap-anywhere">{row.url ?? '–'}</span> },
  { id: 'timestamp', header: 'Time', belowOnPhone: true, cell: (row) => <TimeAgo value={row.timestamp} /> },
]

/** Shows which events match the steps as they are in the form. */
export function MatchingEvents({
  teamId,
  steps,
  isComplete,
}: {
  teamId: number
  steps: ActionStep[]
  isComplete: boolean
}) {
  // A search only when somebody asks, and not for every letter.
  const [asked, setAsked] = useState<ActionStep[] | null>(null)
  const preview = useQuery({ ...previewQuery(teamId, asked ?? []), enabled: asked !== null })
  const isOld = asked !== null && asked !== steps
  return (
    <Panel
      title="Matching events"
      flush={asked !== null}
      actions={
        <Button
          size="sm"
          loading={preview.isFetching}
          disabled={!isComplete}
          onClick={() => (isOld || asked === null ? setAsked(steps) : void preview.refetch())}
        >
          {isOld ? 'Show again' : 'Show events'}
        </Button>
      }
    >
      {asked === null ? (
        <p className="text-muted">See which events of the last 7 days match, also before you save.</p>
      ) : (
        <>
          {preview.data && (
            <p className="px-4 py-3">
              {preview.data.count === 1 ? '1 event matches.' : `${formatNumber(preview.data.count)} events match.`}
              {preview.data.count > preview.data.results.length && ' These are the newest.'}
              {isOld && <span className="text-muted"> The match groups have changed since.</span>}
            </p>
          )}
          <DataTable
            label="Matching events"
            columns={columns}
            rows={preview.data?.results}
            rowKey={(row) => row.uuid}
            error={preview.error}
            onRetry={() => void preview.refetch()}
            empty={<EmptyState title="No event matches" />}
          />
        </>
      )}
    </Panel>
  )
}
