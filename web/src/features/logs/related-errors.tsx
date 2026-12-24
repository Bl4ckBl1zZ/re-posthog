import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { TimeAgo } from '@/components/time'

import { Segmented } from './controls'
import { isSet } from './format'

type Scope = 'span' | 'trace' | 'session'
type Found = [uuid: string, time: string, type: string | null, message: string | null, issue: string | null]

const HOUR = 3_600_000
const written = (time: number) => new Date(time).toISOString().slice(0, 19).replace('T', ' ')

export interface Around {
  time: string
  trace_id: string
  span_id: string
  session: string | null
}

/** Which of them there can be errors for. */
const scopesOf = ({ trace_id, span_id, session }: Around): Scope[] => [
  ...(isSet(span_id) ? (['span'] as const) : []),
  ...(isSet(trace_id) ? (['trace'] as const) : []),
  ...(session ? (['session'] as const) : []),
]

function useErrors(around: Around, scope: Scope | undefined) {
  const middle = Date.parse(around.time)
  // The exceptions of a day, so that only a small part of the events is read.
  const condition = {
    span: 'properties.$span_id IN ({id}, {small})',
    trace: 'properties.$trace_id IN ({id}, {small})',
    session: '$session_id IN ({id}, {small})',
  }
  const id = scope === 'span' ? around.span_id : scope === 'trace' ? around.trace_id : (around.session ?? '')
  const query =
    scope === undefined || Number.isNaN(middle)
      ? null
      : {
          kind: 'HogQLQuery',
          query: `SELECT uuid, timestamp, JSONExtractString(properties.$exception_types, 1), JSONExtractString(properties.$exception_values, 1), properties.$exception_issue_id
FROM events
WHERE event = '$exception' AND ${condition[scope]}
  AND timestamp >= toDateTime({from}, 'UTC') AND timestamp <= toDateTime({to}, 'UTC')
ORDER BY timestamp DESC LIMIT 50`,
          // SDKs write ids in small letters, and we keep them in large ones.
          values: { id, small: id.toLowerCase(), from: written(middle - 12 * HOUR), to: written(middle + 12 * HOUR) },
        }
  return useQueryRun<Found[]>(useTeamId(), query && { query })
}

/** The number for the tab, of the widest scope there is. */
export function useErrorCount(around: Around): number | undefined {
  return useErrors(around, scopesOf(around).at(-1)).data?.results.length
}

/** Exceptions that happened in the same span, trace or session. */
export function RelatedErrors({ around }: { around: Around }) {
  const teamId = useTeamId()
  const scopes = scopesOf(around)
  const [picked, setPicked] = useState<Scope | undefined>(scopes.at(-1))
  const scope = scopes.find((one) => one === picked) ?? scopes.at(-1)
  const { data, error, isRunning, refresh } = useErrors(around, scope)
  if (scope === undefined) {
    return <EmptyState title="Nothing to look for">This has no span, trace or session that an error could share.</EmptyState>
  }
  const labels = { span: 'This span', trace: 'This trace', session: 'This session' }
  return (
    <div className="flex flex-col gap-3">
      <Segmented label="Errors of" options={scopes.map((value) => ({ value, label: labels[value] }))} value={scope} onChange={setPicked} />
      {error ? (
        <ErrorState error={error} onRetry={refresh} />
      ) : !data ? (
        isRunning && <Skeleton className="h-16" />
      ) : data.results.length === 0 ? (
        <EmptyState title="No related errors">No exception shares {labels[scope].toLowerCase()} within 12 hours.</EmptyState>
      ) : (
        <ul aria-label="Related errors" className="divide-y divide-line rounded-md border border-line">
          {data.results.map(([uuid, time, type, message, issue]) => (
            <li key={uuid} className="flex items-start gap-3 px-3 py-2">
              <div className="min-w-0 flex-1">
                {issue ? (
                  <Link
                    to="/project/$teamId/error_tracking/$issueId"
                    params={{ teamId, issueId: issue }}
                    className="font-medium text-accent wrap-anywhere hover:underline"
                  >
                    {type || 'Error'}
                  </Link>
                ) : (
                  <span className="font-medium">{type || 'Error'}</span>
                )}
                {message && <p className="line-clamp-2 text-muted wrap-anywhere">{message}</p>}
              </div>
              <TimeAgo value={time} />
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}
