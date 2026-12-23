import { queryOptions, useQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { CircleCheck } from 'lucide-react'

import { projectPath, request } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { Sparkline } from '@/charts'
import { Badge } from '@/components/badge'
import { LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { TEXT_LINK } from '@/features/auth/layout'
import { plural } from '@/lib/format'

import { DefinitionsHeader } from './header'
import { EFFECTS, explain, type IngestionWarning } from './warnings'

const DAYS = 30

const warningsQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['ingestion-warnings', teamId],
    queryFn: ({ signal }) =>
      request<{ results: IngestionWarning[] }>('GET', projectPath(teamId, 'ingestion_warnings/'), {
        query: { days: DAYS },
        signal,
      }),
    select: ({ results }) => results,
  })

export function IngestionWarningsPage() {
  const { team } = useCurrentProject()
  const { data, error, refetch } = useQuery(warningsQuery(team.id))
  return (
    <>
      <DefinitionsHeader />
      <p className="mb-3 max-w-2xl text-muted">
        What the server could not use as it was sent, or had to change, in the last {DAYS} days.
      </p>
      {error && !data ? (
        <ErrorState error={error} onRetry={() => void refetch()} />
      ) : !data ? (
        <LoadingState label="Loading warnings…" />
      ) : data.length === 0 ? (
        <div className="rounded-lg border border-line bg-surface">
          <EmptyState icon={<CircleCheck size={20} aria-hidden />} title="No warnings">
            Everything that arrived was stored as it was sent.
          </EmptyState>
        </div>
      ) : (
        <ul aria-label="Ingestion warnings" className="flex flex-col gap-3">
          {data.map((warning) => (
            <li key={warning.type}>
              <Warning teamId={team.id} warning={warning} />
            </li>
          ))}
        </ul>
      )}
    </>
  )
}

function Warning({ teamId, warning }: { teamId: number; warning: IngestionWarning }) {
  const { type, count, last_seen_at, per_day, sample } = warning
  const { title, effect, about, advice, page } = explain(type)
  const { label, tone } = EFFECTS[effect]
  const { uuid, timestamp } = sample
  // Dropped events are nowhere to be found.
  const canOpen = effect !== 'dropped' && typeof uuid === 'string' && typeof timestamp === 'string'
  return (
    <article aria-label={title} className="rounded-lg border border-line bg-surface p-4">
      <div className="flex flex-wrap items-start gap-x-6 gap-y-3">
        <div className="min-w-0 flex-1 basis-80">
          <div className="mb-1 flex flex-wrap items-center gap-2">
            <h2 className="text-base font-semibold">{title}</h2>
            <Badge tone={tone}>{label}</Badge>
          </div>
          <p className="max-w-2xl">{about}</p>
          <p className="mt-1 max-w-2xl">
            <span className="font-medium">What to do: </span>
            {advice}{' '}
            {page && (
              <Link to={page} params={{ teamId }} className={TEXT_LINK}>
                Open the settings
              </Link>
            )}
          </p>
        </div>
        <div className="flex flex-col gap-1 sm:items-end">
          <span className="text-lg font-semibold tabular-nums">{plural(count, 'time')}</span>
          <Sparkline title={`${title}, by day`} data={per_day} width={160} height={32} incomplete />
          <span className="text-xs text-muted">
            Last <TimeAgo value={last_seen_at} />
          </span>
        </div>
      </div>
      <details className="mt-3">
        <summary className="cursor-pointer rounded-sm font-medium text-accent">Last example</summary>
        <div className="mt-2 flex flex-col items-start gap-2">
          <div className="w-full">
            <CodeBlock code={JSON.stringify({ type, ...sample }, null, 2)} label="Example" />
          </div>
          {canOpen && (
            <LinkButton
              size="sm"
              to="/project/$teamId/activity/explore"
              params={{ teamId }}
              search={{ open: `${timestamp}|${uuid}` }}
            >
              Open event
            </LinkButton>
          )}
        </div>
      </details>
    </article>
  )
}
