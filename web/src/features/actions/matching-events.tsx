import { useQuery } from '@tanstack/react-query'

import { EventsTable, MatchingEvents as SavedEvents } from '@/features/definitions/matching-events'
import { formatNumber, plural } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type ActionStep, previewQuery } from './api'

interface MatchingEventsProps {
  teamId: number
  /** The action, as long as its form has no changes. */
  saved: { id: number; name: string } | null
  steps: ActionStep[]
  isComplete: boolean
}

/** Which events match, also while the match groups are not saved. */
export function MatchingEvents({ teamId, saved, steps, isComplete }: MatchingEventsProps) {
  if (saved) return <SavedEvents which={{ action: saved.id, name: saved.name }} />
  if (steps.length === 0) return <p className="text-muted">Add a match group to see its events.</p>
  return <Preview teamId={teamId} steps={steps} isComplete={isComplete} />
}

function Preview({ teamId, steps, isComplete }: { teamId: number; steps: ActionStep[]; isComplete: boolean }) {
  // Each search goes through a day of events, so not one for every letter.
  const settled = useSettled(JSON.stringify(steps), 800)
  const isWaiting = settled !== JSON.stringify(steps)
  const preview = useQuery({
    ...previewQuery(teamId, JSON.parse(settled) as ActionStep[]),
    enabled: isComplete && !isWaiting,
    placeholderData: (before) => before,
  })
  const { data } = preview
  return (
    <>
      <p role="status" className="text-muted">
        {!isComplete
          ? 'A filter has no value yet.'
          : isWaiting || preview.isFetching
            ? 'Looking for events…'
            : data &&
              (data.count > data.results.length
                ? `${formatNumber(data.count)} events of the last 24 hours match. These are the newest ${data.results.length}.`
                : `${plural(data.count, 'event')} of the last 24 hours ${data.count === 1 ? 'matches' : 'match'}.`)}
      </p>
      <EventsTable
        rows={data?.results.map((row) => ({
          uuid: row.uuid,
          timestamp: row.timestamp,
          event: row.event,
          note: row.text,
          distinctId: row.distinct_id,
          personId: row.person_id,
          place: row.url ?? '',
          library: row.library ?? '',
        }))}
        error={preview.error}
        onRetry={() => void preview.refetch()}
        search={{}}
      />
    </>
  )
}
