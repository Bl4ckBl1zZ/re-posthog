import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ArrowDownUp, ChevronDown, ChevronRight, CirclePlay, CircleAlert, Eye, Link2, LogOut, MousePointerClick, RefreshCw, Timer, Zap } from 'lucide-react'
import { type ReactNode, useRef, useState } from 'react'

import { explainQueryError } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { Badge } from '@/components/badge'
import { BackLink } from '@/components/back-link'
import { AutoLoad } from '@/components/auto-load'
import { Button, IconButton, LinkButton } from '@/components/button'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState, Skeleton } from '@/components/states'
import { TimeAgo } from '@/components/time'
import { PersonName } from '@/features/persons/person-card'
import { PropertiesTable } from '@/features/persons/properties-table'
import { recordingExistsQuery } from '@/features/replay/exists'
import { RecordingPlayer } from '@/features/replay/recording-dialog'
import { cx } from '@/lib/cx'
import { formatDateTime, formatNumber } from '@/lib/format'
import { eventLabel } from '@/lib/labels'

import { IdCell } from './cells'
import { EventBody } from './event-body'
import { toText } from './explore'
import { ActivityTabs } from './link-tabs'
import { copySessionLink } from './sessions-page'
import { formatSeconds, type SessionDetails, type SessionEvent, sessionCountQuery, sessionQuery, useSessionEvents } from './sessions'

const route = getRouteApi('/signed-in/project/$teamId/activity/sessions/$sessionId')

export function SessionPage() {
  const { team } = useCurrentProject()
  const { sessionId } = route.useParams()
  const client = useQueryClient()
  const session = useQuery(sessionQuery(team.id, sessionId))
  const refresh = () => void client.invalidateQueries({ queryKey: ['session', team.id, sessionId] })
  const problem = session.error && explainQueryError(session.error)
  const name = `Session ${sessionId}`
  // One that does not exist is not worth a place.
  useRecent('session', sessionId, session.data ? name : '')
  return (
    <>
      <ActivityTabs teamId={team.id} />
      <SceneHeader
        name="Session profile"
        icon={<Timer size={20} aria-hidden />}
        back={
          <BackLink to="/project/$teamId/activity/sessions" memoryKey="sessions">
            Sessions
          </BackLink>
        }
        actions={
          <>
            <StarButton type="session" ref={sessionId} name={name} href={`activity/sessions/${encodeURIComponent(sessionId)}`} />
            <Button icon={<Link2 size={14} aria-hidden />} onClick={() => void copySessionLink(team.id, sessionId)}>
              Copy link
            </Button>
            <Button icon={<RefreshCw size={14} aria-hidden />} loading={session.isFetching} onClick={refresh}>
              Refresh
            </Button>
          </>
        }
      />
      {session.data ? (
        <Loaded key={sessionId} id={sessionId} session={session.data} />
      ) : problem ? (
        <ErrorState title={problem.title} error={new Error(problem.detail)} {...(problem.canRetry && { onRetry: refresh })} />
      ) : session.data === null ? (
        <EmptyState
          icon={<Timer size={20} aria-hidden />}
          title="Session not found"
          action={
            <LinkButton to="/project/$teamId/activity/sessions" params={{ teamId: team.id }}>
              All sessions
            </LinkButton>
          }
        >
          There are no events with this session ID, or they are older than 90 days.
        </EmptyState>
      ) : (
        <LoadingState label="Loading session…" />
      )}
    </>
  )
}

const ATTRIBUTION = [
  '$channel_type',
  '$entry_referring_domain',
  '$entry_utm_source',
  '$entry_utm_campaign',
  '$entry_utm_medium',
  '$entry_utm_term',
  '$entry_utm_content',
  '$entry_gclid',
  '$entry_gad_source',
  '$entry_fbclid',
] as const
const PROPERTIES = ['$entry_current_url', '$entry_pathname', '$end_current_url', '$end_pathname', '$last_external_click_url', '$is_bounce'] as const

const some = (session: SessionDetails, names: readonly (keyof SessionDetails)[]) =>
  Object.fromEntries(names.flatMap((name) => (toText(session[name]) === '' ? [] : [[name, session[name]]])))

function Loaded({ id, session }: { id: string; session: SessionDetails }) {
  const { team } = useCurrentProject()
  const [player, setPlayer] = useState<string | undefined>()
  const recording = useRef<HTMLDivElement>(null)
  const count = useQuery(sessionCountQuery(team.id, id)).data
  const exists = useQuery(recordingExistsQuery(team.id, id)).data
  const start = toText(session.$start_timestamp)
  const end = toText(session.$end_timestamp)
  const [views, captures, screens] = [session.$pageview_count, session.$autocapture_count, session.$screen_count].map((value) => Number(toText(value)) || 0) as [number, number, number]
  const other = count === undefined ? 0 : Math.max(0, count - views - captures - screens)
  const kinds = [
    [views, 'pageviews'],
    [captures, 'autocapture'],
    [screens, 'screens'],
  ] as const
  const listed = session.$urls
  const urls = (Array.isArray(listed) ? listed : []).map(toText).filter(Boolean)
  const distinctId = toText(session.distinct_id)
  return (
    <div className="flex flex-col gap-4">
      <dl className="flex flex-wrap gap-x-8 gap-y-3">
        <Fact name="Session ID">
          <IdCell id={id} />
        </Fact>
        <Fact name="Person">
          <PersonName person={distinctId === '' ? undefined : { distinctId }} />
        </Fact>
        <Fact name="Start">
          <span title={formatDateTime(start, team.timezone)}>
            <TimeAgo value={start} />
          </span>
        </Fact>
        <Fact name="End">
          <span title={formatDateTime(end, team.timezone)}>
            <TimeAgo value={end} />
          </span>
        </Fact>
      </dl>
      <div className="grid gap-4 sm:grid-cols-3">
        <Card name="Duration" value={formatSeconds(session.$session_duration)} />
        <Card name="Unique URLs" value={formatNumber(Number(toText(session.$num_uniq_urls)) || 0)} />
        <Card
          name="Total events"
          value={count === undefined ? <Skeleton className="h-8 w-20" /> : formatNumber(count)}
          note={[kinds.filter(([number]) => number > 0).map(([number, name]) => `${formatNumber(number)} ${name}`).join(', '), other > 0 ? `${formatNumber(other)} other` : '']
            .filter(Boolean)
            .join(' + ')}
        />
      </div>
      <div className="divide-y divide-line rounded-lg border border-line bg-surface">
        <Fold title="Session properties" isOpen>
          <PropertiesTable embedded kind="session" label="Properties of the session" properties={some(session, PROPERTIES)} />
        </Fold>
        <Fold title="Attribution">
          <PropertiesTable embedded kind="session" label="Attribution of the session" properties={some(session, ATTRIBUTION)} />
        </Fold>
        <Fold title={`URLs (${urls.length})`}>
          {urls.length === 0 ? (
            <p className="px-4 py-3 text-muted">No URLs in this session.</p>
          ) : (
            <ol className="flex max-h-96 list-decimal flex-col gap-1 overflow-y-auto py-3 pr-4 pl-10">
              {urls.map((url) => (
                <li key={url} className="wrap-anywhere">
                  {/^https?:\/\//i.test(url) ? (
                    <a href={url} target="_blank" rel="noreferrer noopener" className="text-accent hover:underline">
                      {url}
                    </a>
                  ) : (
                    url
                  )}
                </li>
              ))}
            </ol>
          )}
        </Fold>
      </div>
      <div ref={recording} className="rounded-lg border border-line bg-surface">
        <Fold title="Session recording" isOpen>
          {exists === false ? (
            <p className="px-4 py-3 text-muted">No recording available for this session.</p>
          ) : exists === undefined ? (
            <LoadingState label="Looking for the recording…" />
          ) : (
            <div className="h-100">
              {/* Starts anew at the event that was picked. */}
              <RecordingPlayer key={player ?? ''} compact recordingId={id} {...(player !== undefined && { at: player })} />
            </div>
          )}
        </Fold>
      </div>
      <Events
        id={id}
        count={count}
        onJump={
          exists
            ? (at) => {
                setPlayer(at)
                recording.current?.scrollIntoView?.({ block: 'center', behavior: 'smooth' })
              }
            : undefined
        }
      />
    </div>
  )
}

function Fact({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="min-w-0">
      <dt className="text-xs text-muted">{name}</dt>
      <dd className="min-w-0">{children}</dd>
    </div>
  )
}

function Card({ name, value, note }: { name: string; value: ReactNode; note?: string }) {
  return (
    <section aria-label={name} className="rounded-lg border border-line bg-surface p-4">
      <h2 className="text-xs font-medium text-muted">{name}</h2>
      <div className="mt-1 text-2xl font-semibold tabular-nums">{value}</div>
      {note && <p className="mt-1 text-xs text-muted">{note}</p>}
    </section>
  )
}

function Fold({ title, isOpen = false, children }: { title: string; isOpen?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(isOpen)
  const Icon = open ? ChevronDown : ChevronRight
  return (
    <section aria-label={title}>
      <h2>
        <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className="flex h-10 w-full items-center gap-2 px-3 text-left font-semibold hover:bg-sunken">
          <Icon size={16} aria-hidden className="text-muted" />
          {title}
        </button>
      </h2>
      {open && <div className="border-t border-line">{children}</div>}
    </section>
  )
}

function Events({ id, count, onJump }: { id: string; count: number | undefined; onJump: ((at: string) => void) | undefined }) {
  const { team } = useCurrentProject()
  const [isOpen, setOpen] = useState(true)
  const [newestFirst, setNewestFirst] = useState(false)
  const [unfolded, setUnfolded] = useState<ReadonlySet<string>>(new Set())
  const { events, more, error, refetch } = useSessionEvents(team.id, id, newestFirst)
  const toggle = (uuid: string) => {
    const next = new Set(unfolded)
    if (!next.delete(uuid)) next.add(uuid)
    setUnfolded(next)
  }
  const Icon = isOpen ? ChevronDown : ChevronRight
  return (
    <section aria-label="Events of the session" className="rounded-lg border border-line bg-surface">
      <div className="flex min-h-10 flex-wrap items-center gap-2 px-1.5">
        <h2 className="mr-auto">
          <button type="button" aria-expanded={isOpen} onClick={() => setOpen(!isOpen)} className="flex h-8 items-center gap-2 rounded-sm px-1.5 font-semibold hover:bg-sunken">
            <Icon size={16} aria-hidden className="text-muted" />
            Events{count !== undefined && ` (${formatNumber(count)})`}
          </button>
        </h2>
        <Button size="sm" icon={<ArrowDownUp size={14} aria-hidden />} onClick={() => setNewestFirst(!newestFirst)}>
          {newestFirst ? 'Newest first' : 'Oldest first'}
        </Button>
        <Button size="sm" disabled={unfolded.size === 0} onClick={() => setUnfolded(new Set())}>
          Collapse all
        </Button>
      </div>
      {isOpen && (
        <div className="max-h-150 overflow-y-auto border-t border-line">
          {error ? (
            <ErrorState error={error} onRetry={refetch} />
          ) : events === undefined ? (
            <LoadingState label="Loading events…" />
          ) : events.length === 0 ? (
            <EmptyState title="No events found" />
          ) : (
            <>
              <ul className="divide-y divide-line">
                {events.map((event) => (
                  <Item key={event.uuid} event={event} zone={team.timezone} isOpen={unfolded.has(event.uuid)} onToggle={() => toggle(event.uuid)} onJump={onJump} teamId={team.id} />
                ))}
              </ul>
              {more.hasMore && (
                <div className="flex items-center justify-center gap-2 px-3 py-2 text-xs text-muted">
                  {more.isLoading ? 'Loading more events…' : 'Scroll for more'}
                  {!more.isLoading && (
                    <Button size="sm" onClick={more.load}>
                      Load more
                    </Button>
                  )}
                </div>
              )}
              <AutoLoad more={more} count={events.length} />
            </>
          )}
        </div>
      )}
    </section>
  )
}

const ICONS: Record<string, typeof Zap> = { $pageview: Eye, $screen: Eye, $pageleave: LogOut, $autocapture: MousePointerClick, $exception: CircleAlert }

/** `shop.example.com/cart`, without what is behind the path. */
function shortUrl(url: string): string {
  if (!URL.canParse(url)) return url
  const { host, pathname } = new URL(url)
  return `${host}${pathname}`
}

interface ItemProps {
  teamId: number
  event: SessionEvent
  zone: string
  isOpen: boolean
  onToggle: () => void
  onJump: ((at: string) => void) | undefined
}

function Item({ teamId, event, zone, isOpen, onToggle, onJump }: ItemProps) {
  const Icon = ICONS[event.name] ?? Zap
  const Arrow = isOpen ? ChevronDown : ChevronRight
  return (
    <li className={cx(event.isDanger ? 'bg-danger-soft' : event.isWarning && 'bg-warning-soft')}>
      <div className="flex min-h-9 items-center gap-2 px-2">
        <button type="button" aria-expanded={isOpen} onClick={onToggle} className="flex min-w-0 flex-1 items-center gap-2 rounded-sm py-1.5 text-left">
          <Arrow size={14} aria-hidden className="shrink-0 text-muted" />
          <Icon size={14} aria-hidden className={cx('shrink-0', event.isDanger ? 'text-danger' : 'text-muted')} />
          <time dateTime={event.timestamp} className="shrink-0 text-xs text-muted tabular-nums">
            {formatDateTime(event.timestamp, zone)}
          </time>
          <span className="shrink-0 font-medium" title={event.name}>
            {eventLabel(event.name)}
          </span>
          {event.problem !== undefined ? (
            <span className="min-w-0 truncate" title={event.problem}>
              <Badge tone="danger">{event.problem.slice(0, 200)}</Badge>
            </span>
          ) : (
            event.url !== undefined && (
              <span className="min-w-0 truncate text-xs text-muted" title={event.url}>
                {shortUrl(event.url)}
              </span>
            )
          )}
        </button>
        {onJump && <IconButton size="sm" label="Jump to this event in recording" icon={<CirclePlay size={14} aria-hidden />} onClick={() => onJump(event.timestamp)} />}
      </div>
      {isOpen && (
        <div className="max-h-100 overflow-y-auto border-t border-line bg-page p-3">
          <EventBody teamId={teamId} timezone={zone} eventKey={event} />
        </div>
      )}
    </li>
  )
}
