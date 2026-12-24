import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate } from '@tanstack/react-router'
import { Eraser, Link2, Pause, Play, Radio, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import type { QueryAnswer } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton, LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Input } from '@/components/field'
import { FilterBar } from '@/components/filter-bar'
import type { PropertyFilter } from '@/components/property-filter'
import { SceneHeader } from '@/components/scene'
import { EventPicker } from '@/components/series/event-picker'
import { EmptyState, ErrorState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { PersonName } from '@/features/persons/person-card'
import { type PlayedRecording, RecordingDialog } from '@/features/replay/recording-dialog'
import { formatDateTime, formatNumber, plural } from '@/lib/format'
import { eventLabel } from '@/lib/labels'
import { useSettled } from '@/lib/use-settled'

import type { LiveEvent } from './api'
import { IdCell } from './cells'
import { copyEventLink, eventMenu } from './event-menu'
import { ActivityTabs } from './link-tabs'
import { PlayButton } from './play-button'
import { useFilterKey } from './tools'
import { useLiveEvents } from './use-live-events'

const route = getRouteApi('/signed-in/project/$teamId/activity/live')

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : undefined)
const pageOf = ({ properties }: LiveEvent) => text(properties.$current_url) ?? text(properties.$screen_name)

/** What the stream can be narrowed down by: properties of the event with one of some values. */
export function toStreamFilter(filters: readonly PropertyFilter[]): string {
  const values = filters.flatMap((filter) => (filter.type === 'event' || filter.type === 'feature') && (filter.operator ?? 'exact') === 'exact' && filter.value !== undefined && filter.value !== null ? [[filter.key, filter.value] as const] : [])
  return values.length > 0 ? JSON.stringify(Object.fromEntries(values)) : ''
}

/** Someone is there if they sent something in the last five minutes, and a recording if it got something. */
function useOnline(teamId: number): number | undefined {
  return useQuery({
    queryKey: ['live-users', teamId],
    queryFn: async ({ signal }) => {
      const query = 'SELECT uniq(person_id) FROM events WHERE timestamp > now() - INTERVAL 5 MINUTE AND timestamp <= now()'
      const body = { query: { kind: 'HogQLQuery', query, tags: { productKey: 'web_analytics', name: 'online' } }, refresh: 'force_blocking' }
      const { results } = await request<QueryAnswer<[number][]>>('POST', environmentPath(teamId, 'query/'), { body, signal })
      return results[0]?.[0]
    },
    // Only while the tab is in sight, which is the default.
    refetchInterval: 30_000,
    retry: false,
  }).data
}

export function LivePage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const go = useNavigate()
  const client = useQueryClient()
  const [paused, setPaused] = useState(false)
  const isHidden = useIsHidden()
  const [person, setPerson] = useState(search.person ?? '')
  const event = search.event ?? ''
  const filters = search.filters ?? []
  const filter = { event, person: useSettled(person.trim(), 400), properties: toStreamFilter(filters) }
  const { events, total, status, error, clear, retry } = useLiveEvents(team.id, filter, paused || isHidden)
  const online = useOnline(team.id)
  const [playing, setPlaying] = useState<PlayedRecording | null>(null)
  // The list moves on. What is open next to it stays until it is closed.
  const [selected, setSelected] = useState<LiveEvent | null>(null)
  const bar = useRef<HTMLDivElement>(null)
  useFilterKey(bar)

  useEffect(() => {
    void navigate({ search: (before) => ({ ...before, person: filter.person || undefined }), replace: true })
  }, [navigate, filter.person])

  const columns: Column<LiveEvent>[] = [
    {
      id: 'event',
      header: 'Event',
      width: '16rem',
      cell: (item) => (
        <button
          type="button"
          title={item.event}
          aria-pressed={item.uuid === selected?.uuid}
          onClick={() => setSelected(item.uuid === selected?.uuid ? null : item)}
          className="max-w-full truncate rounded-sm text-left align-middle font-medium hover:text-accent hover:underline"
        >
          {eventLabel(item.event)}
        </button>
      ),
    },
    { id: 'person', header: 'Person', width: '14rem', cell: (item) => <PersonName person={{ distinctId: item.distinct_id }} /> },
    {
      id: 'page',
      header: 'URL / Screen',
      width: '20rem',
      cell: (item) => <span title={pageOf(item)}>{pageOf(item) ?? <span className="text-muted">–</span>}</span>,
    },
    {
      id: 'recording',
      header: 'Recording',
      hideHeader: true,
      width: '3.5rem',
      cell: (item) => <PlayButton sessionId={text(item.properties.$session_id)} onPlay={(sessionId) => setPlaying({ sessionId, at: item.timestamp })} />,
    },
    {
      id: 'time',
      header: 'Time',
      width: '9rem',
      cell: (item) => <TimeAgo value={item.timestamp} />,
    },
  ]

  const failed = status === 'failed' && error
  const isNarrow = filter.event !== '' || filter.person !== '' || filter.properties !== ''
  return (
    <>
      <ActivityTabs teamId={team.id} />
      <SceneHeader
        name="Live events"
        icon={<Radio size={20} aria-hidden />}
        description="Real-time events from your app or website. A busy project may skip some here, but all are stored."
      />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <div className="mr-auto flex flex-wrap items-center gap-3">
          <span className="flex items-center gap-1.5" title="Persons with an event in the last 5 minutes">
            <span aria-hidden className={online ? 'size-2 rounded-full bg-success' : 'size-2 rounded-full bg-muted'} />
            <span className="tabular-nums">Users online: {online === undefined ? '…' : formatNumber(online)}</span>
          </span>
          <StatusBadge status={paused ? 'paused' : status} />
          <span className="text-xs text-muted tabular-nums">{plural(total, 'event')} since you opened this page</span>
        </div>
        <Button icon={<Eraser size={14} aria-hidden />} onClick={clear} disabledReason={events.length === 0 ? 'There are no events' : undefined}>
          Clear
        </Button>
        <div ref={bar} className="contents">
          <FilterBar
            teamId={team.id}
            groups={['event_properties', 'feature_flags']}
            filters={filters}
            onChange={(next) => void navigate({ search: (before) => ({ ...before, filters: next.length > 0 ? next : undefined }) })}
          >
            <div className="w-48">
              <EventPicker
                teamId={team.id}
                onlyEvents
                aria-label="Event"
                value={{ type: 'event', event: event || null }}
                onChange={(entity) => entity.type === 'event' && void navigate({ search: (before) => ({ ...before, event: entity.event ?? undefined }) })}
              />
            </div>
            <div className="w-48">
              <Input aria-label="Distinct ID" placeholder="Distinct ID" value={person} onValueChange={setPerson} />
            </div>
          </FilterBar>
        </div>
        <Button variant={paused ? 'primary' : 'secondary'} icon={paused ? <Play size={14} aria-hidden /> : <Pause size={14} aria-hidden />} onClick={() => setPaused(!paused)}>
          {paused ? 'Play' : 'Pause'}
        </Button>
      </div>
      {filters.some((one) => toStreamFilter([one]) === '') && (
        <p role="status" className="mb-3 text-warning">
          Live events can only be filtered with “equals”. The other conditions are not used here.
        </p>
      )}
      <div className="flex flex-col gap-4 xl:flex-row xl:items-start">
        <div className="min-w-0 flex-1 rounded-lg border border-line bg-surface">
          {failed ? (
            <ErrorState error={failed} title="The stream could not be opened" onRetry={retry} />
          ) : (
            <DataTable
              label="Live events"
              columns={columns}
              rows={events}
              rowKey={(item) => item.uuid}
              height="calc(100dvh - 16rem)"
              selectedKey={selected?.uuid ?? null}
              rowMenu={(item) => {
                const [make, , ...others] = eventMenu({ uuid: item.uuid, timestamp: item.timestamp, name: item.event, issueId: text(item.properties.$exception_issue_id), traceId: text(item.properties.$ai_trace_id) }, { teamId: team.id, client, go: (href) => void go({ href }) })
                const note = 'It can take a minute until the event is in the explorer.'
                return [{ label: 'Copy link to event', icon: <Link2 size={14} aria-hidden />, onSelect: () => void copyEventLink(team.id, item, note) }, make, ...others]
              }}
              empty={
                <EmptyState
                  icon={<Radio size={20} aria-hidden />}
                  title={paused ? 'Stream paused' : 'Waiting for events…'}
                  action={
                    <LinkButton to="/project/$teamId/settings/install" params={{ teamId: team.id }}>
                      How to send events
                    </LinkButton>
                  }
                >
                  {isNarrow ? 'Only events that match your filters appear here.' : 'Use your app, and its events appear here within a second or two.'}
                </EmptyState>
              }
            />
          )}
        </div>
        {selected && <Details event={selected} timezone={team.timezone} onClose={() => setSelected(null)} />}
      </div>
      <RecordingDialog recording={playing} onClose={() => setPlaying(null)} />
    </>
  )
}

/** Nobody looks at a tab that is out of sight. It goes on by itself. */
function useIsHidden(): boolean {
  const [isHidden, setHidden] = useState(() => document.visibilityState === 'hidden')
  useEffect(() => {
    const look = () => setHidden(document.visibilityState === 'hidden')
    document.addEventListener('visibilitychange', look)
    return () => document.removeEventListener('visibilitychange', look)
  }, [])
  return isHidden
}

function StatusBadge({ status }: { status: 'paused' | 'connecting' | 'open' | 'reconnecting' | 'failed' }) {
  return (
    <span role="status">
      {status === 'open' && <Badge tone="success">Live</Badge>}
      {status === 'paused' && <Badge>Paused</Badge>}
      {status === 'connecting' && <Badge>Connecting</Badge>}
      {status === 'reconnecting' && <Badge tone="warning">Reconnecting</Badge>}
      {status === 'failed' && <Badge tone="danger">Not connected</Badge>}
    </span>
  )
}

function Details({ event, timezone, onClose }: { event: LiveEvent; timezone: string; onClose: () => void }) {
  const panel = useRef<HTMLElement>(null)
  // On small screens the details are below the table, out of sight.
  useEffect(() => {
    panel.current?.scrollIntoView({ block: 'nearest' })
  }, [event.uuid])
  return (
    <section ref={panel} aria-label={`Details of ${event.event}`} className="min-w-0 rounded-lg border border-line bg-surface p-4 xl:w-96 xl:shrink-0">
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="min-w-0">
          <h2 className="text-base font-semibold wrap-anywhere">{eventLabel(event.event)}</h2>
          <p className="text-muted tabular-nums">{formatDateTime(event.timestamp, timezone)}</p>
        </div>
        <IconButton label="Close details" icon={<X size={16} aria-hidden />} onClick={onClose} />
      </div>
      <dl className="mb-3 grid grid-cols-[6rem_1fr] items-center gap-y-1">
        <dt className="text-muted">Distinct ID</dt>
        <dd className="min-w-0">
          <IdCell id={event.distinct_id} />
        </dd>
        <dt className="text-muted">Event ID</dt>
        <dd className="min-w-0">
          <IdCell id={event.uuid} />
        </dd>
      </dl>
      <div className="[&_pre]:max-h-[60vh]">
        <CodeBlock code={JSON.stringify(event.properties, null, 2)} label="Properties" />
      </div>
    </section>
  )
}
