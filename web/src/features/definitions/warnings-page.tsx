import { queryOptions, useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { CircleCheck, TriangleAlert } from 'lucide-react'

import { projectPath, request } from '@/api/request'
import { useTeamId } from '@/app/session'
import { Sparkline } from '@/charts'
import { Badge } from '@/components/badge'
import { LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Input } from '@/components/field'
import { SceneHeader } from '@/components/scene'
import { EmptyState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { TEXT_LINK } from '@/features/auth/layout'
import { formatNumber } from '@/lib/format'

import { useSearchText } from '@/lib/search-text'
import { EFFECTS, explain, type IngestionWarning } from './warnings'

const route = getRouteApi('/signed-in/project/$teamId/data-management/ingestion-warnings')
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
  const teamId = useTeamId()
  const { q } = route.useSearch()
  const navigate = route.useNavigate()
  const [text, setText] = useSearchText(q, (next) => void navigate({ search: { q: next }, replace: true }))
  const { data, error, refetch } = useQuery(warningsQuery(teamId))
  const wanted = text.trim().toLowerCase()
  // The example has the ids of its event, person and session.
  const rows = data?.filter(({ type, sample }) => `${type} ${explain(type).title} ${JSON.stringify(sample)}`.toLowerCase().includes(wanted))
  const columns: Column<IngestionWarning>[] = [
    {
      id: 'warning',
      header: 'Warning',
      cell: ({ type }) => {
        const { title, effect } = explain(type)
        const { label, tone } = EFFECTS[effect]
        return (
          <span className="flex flex-wrap items-center gap-2">
            <span className="wrap-anywhere">{title}</span>
            <Badge tone={tone}>{label}</Badge>
          </span>
        )
      },
    },
    {
      id: 'graph',
      header: 'Graph',
      belowOnPhone: true,
      cell: ({ type, per_day }) => <Sparkline title={`${explain(type).title}, by day`} data={per_day} width={160} height={32} incomplete />,
    },
    { id: 'count', header: 'Events', align: 'right', belowOnPhone: true, cell: ({ count }) => formatNumber(count), sortValue: ({ count }) => count },
    {
      id: 'seen',
      header: 'Last seen',
      align: 'right',
      belowOnPhone: true,
      cell: ({ last_seen_at }) => <TimeAgo value={last_seen_at} />,
      sortValue: ({ last_seen_at }) => last_seen_at,
    },
  ]
  return (
    <>
      <SceneHeader
        name="Event ingestion warnings"
        description="Data ingestion related warnings from past 30 days."
        canEdit={false}
        icon={<TriangleAlert size={20} aria-hidden />}
      />
      {data?.length === 0 ? (
        <div className="rounded-lg border border-line bg-surface">
          <EmptyState
            icon={<CircleCheck size={20} aria-hidden />}
            title="Nice! No ingestion warnings in the past 30 days"
            action={
              <LinkButton variant="primary" to="/project/$teamId/data-management/events" params={{ teamId }}>
                Explore your events
              </LinkButton>
            }
          >
            Your incoming events look clean. If we detect any issues with your data, we’ll show them here.
          </EmptyState>
        </div>
      ) : (
        <>
          <div className="mb-3">
            <Input
              type="search"
              aria-label="Search warnings"
              placeholder="Try pasting a person or session id or an ingestion warning type"
              value={text}
              onValueChange={setText}
            />
          </div>
          <div className="rounded-lg border border-line bg-surface">
            <DataTable
              label="Ingestion warnings"
              columns={columns}
              rows={rows}
              rowKey={({ type }) => type}
              defaultSort={{ column: 'seen', descending: true }}
              expand={(warning) => <Details teamId={teamId} warning={warning} />}
              error={error}
              onRetry={() => void refetch()}
              empty={<EmptyState title="No warnings found">The search looks at the kind of warning and at its last example.</EmptyState>}
            />
          </div>
        </>
      )}
    </>
  )
}

/** What a warning means, what to do about it, and the last event that it was about. */
function Details({ teamId, warning: { type, sample } }: { teamId: number; warning: IngestionWarning }) {
  const { effect, about, advice, page } = explain(type)
  const { uuid, timestamp } = sample
  // Dropped events are nowhere to be found.
  const canOpen = effect !== 'dropped' && typeof uuid === 'string' && typeof timestamp === 'string'
  return (
    <div className="flex flex-col items-start gap-3 p-4">
      <div className="max-w-3xl">
        <p>{about}</p>
        <p className="mt-1">
          <span className="font-medium">What to do: </span>
          {advice}{' '}
          {page && (
            <Link to={page} params={{ teamId }} className={TEXT_LINK}>
              Open the settings
            </Link>
          )}
        </p>
      </div>
      <div className="w-full">
        <h2 className="mb-1 font-medium">Last example</h2>
        <CodeBlock code={JSON.stringify({ type, ...sample }, null, 2)} label="Example" />
      </div>
      {canOpen && (
        <LinkButton size="sm" to="/project/$teamId/activity/explore" params={{ teamId }} search={{ open: `${timestamp}|${uuid}` }}>
          Open event
        </LinkButton>
      )}
    </div>
  )
}
