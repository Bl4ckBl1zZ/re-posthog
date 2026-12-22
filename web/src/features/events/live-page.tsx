import { getRouteApi } from '@tanstack/react-router'
import { Eraser, Pause, Play, Radio, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton, LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Input } from '@/components/field'
import { PageHeader } from '@/components/page'
import { EmptyState, ErrorState } from '@/components/states'
import { type Column, DataTable } from '@/components/table'
import { formatDateTime, plural } from '@/lib/format'

import type { LiveEvent } from './api'
import { useLiveEvents } from './use-live-events'

const route = getRouteApi('/signed-in/project/$teamId/activity/live')

/** Waits until typing stops, because each change starts a new stream. */
function useSettled(value: string, ms = 400) {
  const [settled, setSettled] = useState(value)
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), ms)
    return () => clearTimeout(timer)
  }, [value, ms])
  return settled
}

function pageOf({ properties }: LiveEvent): string {
  const { $current_url: url, $screen_name: screen } = properties
  if (typeof url === 'string') return URL.canParse(url) ? new URL(url).pathname : url
  return typeof screen === 'string' ? screen : ''
}

export function LivePage() {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [paused, setPaused] = useState(false)
  const [event, setEvent] = useState(search.event ?? '')
  const [person, setPerson] = useState(search.person ?? '')
  const filter = { event: useSettled(event.trim()), person: useSettled(person.trim()) }
  const { events, total, status, error, clear } = useLiveEvents(team.id, filter, paused)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  // The list moves on. What is open next to it stays until it is closed.
  const [selected, setSelected] = useState<LiveEvent | null>(null)
  const select = (next: LiveEvent | null) => {
    setSelected(next)
    setSelectedId(next?.uuid ?? null)
  }

  useEffect(() => {
    void navigate({
      search: { ...(filter.event && { event: filter.event }), ...(filter.person && { person: filter.person }) },
      replace: true,
    })
  }, [navigate, filter.event, filter.person])

  const columns: Column<LiveEvent>[] = [
    {
      id: 'time',
      header: `Time (${team.timezone})`,
      width: '11rem',
      cell: (item) => <span className="tabular-nums">{formatDateTime(item.timestamp, team.timezone)}</span>,
    },
    {
      id: 'event',
      header: 'Event',
      width: '14rem',
      cell: (item) => (
        <button
          type="button"
          aria-pressed={item.uuid === selectedId}
          onClick={() => select(item.uuid === selectedId ? null : item)}
          className="max-w-full truncate rounded-sm text-left align-middle font-medium text-accent hover:underline"
        >
          {item.event}
        </button>
      ),
    },
    {
      id: 'person',
      header: 'Distinct ID',
      width: '14rem',
      cell: (item) => <span className="font-mono text-xs">{item.distinct_id}</span>,
    },
    { id: 'page', header: 'Page or screen', width: '14rem', cell: pageOf },
  ]

  const failed = status === 'failed' && error
  return (
    <>
      <PageHeader
        title="Live events"
        description="Events as they arrive. For a check of your set-up: a busy project may skip some here, but all are stored."
        actions={
          <>
            <StatusBadge status={paused ? 'paused' : status} />
            <Button
              icon={paused ? <Play size={14} aria-hidden /> : <Pause size={14} aria-hidden />}
              onClick={() => setPaused(!paused)}
            >
              {paused ? 'Resume' : 'Pause'}
            </Button>
            <Button icon={<Eraser size={14} aria-hidden />} onClick={clear} disabled={events.length === 0}>
              Clear
            </Button>
          </>
        }
      />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <div className="w-full sm:w-56">
          <Input aria-label="Event name" placeholder="Event name" value={event} onValueChange={setEvent} />
        </div>
        <div className="w-full sm:w-56">
          <Input aria-label="Distinct ID" placeholder="Distinct ID" value={person} onValueChange={setPerson} />
        </div>
        <span className="text-muted tabular-nums">{plural(total, 'event')} since you opened this page</span>
      </div>
      <div className="flex flex-col gap-4 xl:flex-row xl:items-start">
        <div className="min-w-0 flex-1 rounded-lg border border-line bg-surface">
          {failed ? (
            <ErrorState error={failed} title="The stream could not be opened" />
          ) : (
            <DataTable
              label="Live events"
              columns={columns}
              rows={events}
              rowKey={(item) => item.uuid}
              height="calc(100dvh - 14rem)"
              selectedKey={selectedId}
              empty={
                <EmptyState
                  icon={<Radio size={20} aria-hidden />}
                  title={paused ? 'Paused' : 'Waiting for events'}
                  action={
                    <LinkButton to="/project/$teamId/settings/install" params={{ teamId: team.id }}>
                      How to send events
                    </LinkButton>
                  }
                >
                  {filter.event || filter.person
                    ? 'Only events that match your filters appear here.'
                    : 'Use your app, and its events appear here within a second or two.'}
                </EmptyState>
              }
            />
          )}
        </div>
        {selected && <Details event={selected} timezone={team.timezone} onClose={() => select(null)} />}
      </div>
    </>
  )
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
    <section
      ref={panel}
      aria-label={`Details of ${event.event}`}
      className="min-w-0 rounded-lg border border-line bg-surface p-4 xl:w-96 xl:shrink-0"
    >
      <div className="mb-3 flex items-start justify-between gap-2">
        <div className="min-w-0">
          <h2 className="text-base font-semibold wrap-anywhere">{event.event}</h2>
          <p className="text-muted tabular-nums">{formatDateTime(event.timestamp, timezone)}</p>
        </div>
        <IconButton label="Close details" icon={<X size={16} aria-hidden />} onClick={onClose} />
      </div>
      <dl className="mb-3 grid grid-cols-[6rem_1fr] gap-y-1">
        <dt className="text-muted">Distinct ID</dt>
        <dd className="font-mono text-xs leading-5 wrap-anywhere">{event.distinct_id}</dd>
        <dt className="text-muted">UUID</dt>
        <dd className="font-mono text-xs leading-5 wrap-anywhere">{event.uuid}</dd>
      </dl>
      <div className="[&_pre]:max-h-[60vh]">
        <CodeBlock code={JSON.stringify(event.properties, null, 2)} label="Properties" />
      </div>
    </section>
  )
}
