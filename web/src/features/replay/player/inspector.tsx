import { useQuery } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { useVirtualizer } from '@tanstack/react-virtual'
import {
  Bug,
  ChevronDown,
  ChevronRight,
  Ellipsis,
  EyeOff,
  Eye,
  Globe,
  MessageSquare,
  MousePointerClick,
  Moon,
  Network,
  Settings,
  Terminal,
  Zap,
} from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Input } from '@/components/field'
import { Menu, MenuItem, MenuLink } from '@/components/menu'
import { Popover } from '@/components/popover'
import { EmptyState, LoadingState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { newInsightLink } from '@/features/insights/links'
import { PropertiesTable } from '@/features/persons/properties-table'
import { cx } from '@/lib/cx'
import { formatCompact } from '@/lib/format'
import { eventLabel } from '@/lib/labels'

import { eventPropertiesQuery, type SessionEvent } from '../api'
import { formatClock, formatMoment, shortUrl } from '../format'
import {
  CONSOLE_KINDS,
  type ConsoleKind,
  EVENT_KINDS,
  type EventKind,
  NETWORK_KINDS,
  type NetworkKind,
  setPreferences,
  toggled,
  usePreferences,
} from '../preferences'
import type { PlayerState } from './controller'
import { type Entry, eventKind, networkKind, type Sources, toEntries } from './entries'
import type { NetworkRequest } from './logs'
import { BEFORE } from './timeline'

const EVENT_LABELS: Record<EventKind, string> = {
  posthog: 'Of the SDK',
  custom: 'Custom',
  pageview: 'Pageview / Screen',
  autocapture: 'Autocapture',
  exceptions: 'Exceptions',
}
const CONSOLE_LABELS: Record<ConsoleKind, string> = { info: 'Info', warn: 'Warn', error: 'Error' }
const NETWORK_LABELS: Record<NetworkKind, string> = { fetch: 'Fetch/XHR', doc: 'Doc', js: 'JS', css: 'CSS', img: 'Img', other: 'Other' }

interface InspectorProps {
  sessionId?: string | undefined
  sources: Sources
  /** Something of it is still being loaded. */
  isLoading?: boolean
  error?: Error | null
  state: PlayerState
  start: number
  zone?: string | undefined
  onSeek: (time: number) => void
  /** Whether the project records them, to say why there is nothing. */
  capturesConsole?: boolean | undefined
  capturesNetwork?: boolean | undefined
  /** Copies the address of a moment. */
  onCopyLink?: ((time: number) => void) | undefined
}

/** Everything that happened, in one list that goes along with the player. */
export function Inspector(props: InspectorProps) {
  const { sessionId, sources, isLoading = false, error, state, start, zone, onSeek, onCopyLink } = props
  const chosen = usePreferences()
  const { events, console, network, comments, follows, clock } = chosen
  const [search, setSearch] = useState('')
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set())
  const isShared = sessionId === undefined
  const entries = useMemo(
    () => toEntries(sources, { events, console, network, comments }, search),
    [sources, events, console, network, comments, search],
  )
  const count = {
    events: countBy(sources.events, ({ event }) => eventKind(event)),
    console: countBy(sources.lines, ({ level }) => level),
    network: countBy(sources.requests, networkKind),
  }
  const current = entries.findLastIndex(({ time }) => time <= state.time)
  const scroller = useRef<HTMLDivElement>(null)
  const virtualizer = useVirtualizer({
    count: entries.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => 33,
    overscan: 10,
    getItemKey: (index) => entries[index]?.id ?? index,
  })
  useEffect(() => {
    if (follows && current >= 0) virtualizer.scrollToIndex(current, { align: 'center' })
  }, [virtualizer, follows, current])

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex flex-col gap-2 border-b border-line p-2">
        <div className="flex flex-wrap items-center gap-1">
          {!isShared && (
            <Kinds
              label="Events"
              icon={<Zap size={14} aria-hidden />}
              all={EVENT_KINDS}
              labels={EVENT_LABELS}
              chosen={events}
              usual={[...EVENT_KINDS]}
              counts={count.events}
              onChange={(next) => setPreferences({ events: next })}
            />
          )}
          <Kinds
            label="Console"
            icon={<Terminal size={14} aria-hidden />}
            all={CONSOLE_KINDS}
            labels={CONSOLE_LABELS}
            chosen={console}
            usual={['warn', 'error']}
            counts={count.console}
            hint={props.capturesConsole === false ? 'Console messages are not recorded.' : undefined}
            onChange={(next) => setPreferences({ console: next })}
          />
          <Kinds
            label="Network"
            icon={<Network size={14} aria-hidden />}
            all={NETWORK_KINDS}
            labels={NETWORK_LABELS}
            chosen={network}
            usual={['fetch', 'doc']}
            counts={count.network}
            hint={props.capturesNetwork === false ? 'Requests are not recorded.' : undefined}
            onChange={(next) => setPreferences({ network: next })}
          />
          {!isShared && (
            <Button
              size="sm"
              variant={comments ? 'secondary' : 'ghost'}
              aria-pressed={comments}
              icon={<MessageSquare size={14} aria-hidden />}
              onClick={() => setPreferences({ comments: !comments })}
            >
              Comments <Count value={sources.remarks.length} />
            </Button>
          )}
        </div>
        <Input aria-label="Search in what happened" type="search" placeholder="Search…" value={search} onValueChange={setSearch} />
      </div>
      {error && (
        <div className="p-2">
          <Banner tone="danger">{`The events could not be loaded: ${error.message}`}</Banner>
        </div>
      )}
      {!state.isComplete && <p className="px-3 pt-2 text-xs text-muted">Requests are only of what is loaded so far.</p>}
      {entries.length === 0 ? (
        <div className="min-h-0 flex-1">
          {isLoading ? <LoadingState label="Loading events…" /> : <EmptyState title={search === '' ? 'Nothing to show' : 'Nothing found'} />}
        </div>
      ) : (
        <div ref={scroller} role="region" aria-label="What happened" tabIndex={0} className="relative min-h-0 flex-1 overflow-auto">
          <ol className="relative" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((item) => {
              const entry = entries[item.index]
              if (!entry) return null
              return (
                <li
                  key={item.key}
                  ref={virtualizer.measureElement}
                  data-index={item.index}
                  aria-current={item.index === current ? 'time' : undefined}
                  className={cx('absolute inset-x-0 top-0 border-b border-line', item.index === current && 'bg-accent-soft')}
                  style={{ transform: `translateY(${item.start}px)` }}
                >
                  <Line
                    entry={entry}
                    sessionId={sessionId}
                    moment={formatMoment(entry.time, start, clock, zone)}
                    isOpen={open.has(entry.id)}
                    onToggle={() => {
                      const next = new Set(open)
                      if (!next.delete(entry.id)) next.add(entry.id)
                      setOpen(next)
                    }}
                    onSeek={() => onSeek(entry.time - BEFORE)}
                    onCopyLink={onCopyLink && (() => onCopyLink(entry.time))}
                  />
                </li>
              )
            })}
          </ol>
        </div>
      )}
      <div className="flex items-center gap-1 border-t border-line p-1.5">
        <Button
          size="sm"
          variant={follows ? 'secondary' : 'ghost'}
          aria-pressed={follows}
          title="The list goes along with the player"
          onClick={() => setPreferences({ follows: !follows })}
        >
          Sync
        </Button>
        <span className="flex-1" />
        <span className="px-1 text-xs text-muted">{formatCompact(entries.length)} lines</span>
      </div>
    </div>
  )
}

function countBy<Row, Kind extends string>(rows: readonly Row[], kindOf: (row: Row) => Kind) {
  const counts = new Map<Kind, number>()
  for (const row of rows) counts.set(kindOf(row), (counts.get(kindOf(row)) ?? 0) + 1)
  return counts
}

function Count({ value }: { value: number }) {
  return <span className="text-xs text-muted tabular-nums">{formatCompact(value)}</span>
}

interface KindsProps<Kind extends string> {
  label: string
  icon: ReactNode
  all: readonly Kind[]
  labels: Record<Kind, string>
  chosen: readonly Kind[]
  /** What comes back when it is switched on again. */
  usual: Kind[]
  counts: ReadonlyMap<Kind, number>
  /** Why there may be nothing. */
  hint?: string | undefined
  onChange: (kinds: Kind[]) => void
}

/** Switches a kind of line on and off, with finer choices behind the arrow. */
function Kinds<Kind extends string>({ label, icon, all, labels, chosen, usual, counts, hint, onChange }: KindsProps<Kind>) {
  const isOn = chosen.length > 0
  const total = [...counts.values()].reduce((sum, count) => sum + count, 0)
  return (
    <span className="inline-flex items-center">
      <Button size="sm" variant={isOn ? 'secondary' : 'ghost'} aria-pressed={isOn} icon={icon} onClick={() => onChange(isOn ? [] : usual)}>
        {label} <Count value={total} />
      </Button>
      <Popover
        label={`${label}: what is shown`}
        trigger={<IconButton size="sm" label={`Choose ${label.toLowerCase()}`} icon={<ChevronDown size={14} aria-hidden />} />}
      >
        <div className="flex min-w-48 flex-col gap-2 p-3">
          {all.map((kind) => (
            <Checkbox
              key={kind}
              label={
                <>
                  {labels[kind]} <Count value={counts.get(kind) ?? 0} />
                </>
              }
              checked={chosen.includes(kind)}
              onChange={() => onChange(toggled(chosen, kind))}
            />
          ))}
        </div>
      </Popover>
      {hint !== undefined && total === 0 && <SettingsLink why={hint} />}
    </span>
  )
}

/** Not on shared pages: they are in no project. */
function SettingsLink({ why }: { why: string }) {
  const teamId = useTeamId()
  return (
    <LinkButton
      size="sm"
      variant="ghost"
      aria-label={`${why} Open the settings`}
      title={`${why} Open the settings`}
      icon={<Settings size={14} aria-hidden />}
      to="/project/$teamId/replay/settings"
      params={{ teamId }}
    />
  )
}

interface LineProps {
  entry: Entry
  sessionId: string | undefined
  moment: string
  isOpen: boolean
  onToggle: () => void
  onSeek: () => void
  onCopyLink: (() => void) | undefined
}

/** A click goes to a moment before it. The arrow opens the details, and leaves the player where it is. */
function Line({ entry, sessionId, moment, isOpen, onToggle, onSeek, onCopyLink }: LineProps) {
  if (entry.kind === 'inactivity' || entry.kind === 'tab') {
    const isAway = entry.kind === 'inactivity' || entry.isHidden
    return (
      <button type="button" onClick={onSeek} className="flex h-8 w-full items-center gap-2 bg-sunken/60 px-2 text-xs text-muted hover:bg-sunken">
        <Moment>{moment}</Moment>
        {entry.kind === 'inactivity' ? <Moon size={14} aria-hidden /> : isAway ? <EyeOff size={14} aria-hidden /> : <Eye size={14} aria-hidden />}
        {entry.kind === 'inactivity' ? `Inactive for ${formatClock(entry.seconds)}` : entry.isHidden ? 'The page went to the background' : 'The page came back'}
      </button>
    )
  }
  const isError = (entry.kind === 'event' && entry.event.event === '$exception') || (entry.kind === 'console' && entry.line.level === 'error')
  return (
    <>
      <div className="flex items-center pr-1">
        <button type="button" onClick={onSeek} className="flex h-8 min-w-0 flex-1 items-center gap-2 px-2 text-left outline-offset-[-2px] hover:bg-sunken/60">
          <Moment>{moment}</Moment>
          <span className={cx('shrink-0', isError ? 'text-danger' : 'text-muted')}>
            <Sign entry={entry} />
          </span>
          <Text entry={entry} />
        </button>
        {sessionId !== undefined && <LineMenu entry={entry} sessionId={sessionId} onCopyLink={onCopyLink} />}
        <IconButton
          size="sm"
          label={isOpen ? 'Close details' : 'Open details'}
          aria-expanded={isOpen}
          icon={isOpen ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
          onClick={onToggle}
        />
      </div>
      {isOpen && (
        <div className="px-2 pb-2">
          <Details entry={entry} sessionId={sessionId} />
        </div>
      )}
    </>
  )
}

const Moment = ({ children }: { children: string }) => <span className="w-14 shrink-0 text-right text-xs text-muted tabular-nums">{children}</span>

function Sign({ entry }: { entry: Entry }) {
  if (entry.kind === 'console') return <Terminal size={14} aria-hidden />
  if (entry.kind === 'network') return <Network size={14} aria-hidden />
  if (entry.kind === 'comment') return entry.remark.isEmoji ? <span aria-hidden>{entry.remark.text}</span> : <MessageSquare size={14} aria-hidden />
  if (entry.kind !== 'event') return null
  const kind = eventKind(entry.event.event)
  if (kind === 'pageview') return <Globe size={14} aria-hidden />
  if (kind === 'autocapture') return <MousePointerClick size={14} aria-hidden />
  if (kind === 'exceptions') return <Bug size={14} aria-hidden />
  return <Zap size={14} aria-hidden />
}

const isFailed = ({ status }: NetworkRequest) => status !== null && status >= 400

function Text({ entry }: { entry: Entry }) {
  if (entry.kind === 'event') {
    const { event, primary, text, url } = entry.event
    return (
      <>
        <span className={cx('max-w-[60%] shrink-0 truncate font-medium', event === '$exception' && 'text-danger')} title={event}>
          {eventLabel(event)}
        </span>
        <span className="min-w-0 truncate text-xs text-muted">{primary || text || shortUrl(url)}</span>
      </>
    )
  }
  if (entry.kind === 'console') {
    const { level, text } = entry.line
    return (
      <>
        {level !== 'info' && <Badge tone={level === 'error' ? 'danger' : 'warning'}>{level}</Badge>}
        <span className="min-w-0 truncate font-mono text-xs">{text}</span>
      </>
    )
  }
  if (entry.kind === 'network') {
    const { request } = entry
    return (
      <>
        {request.status !== null && <Badge {...(isFailed(request) && { tone: 'danger' as const })}>{request.status}</Badge>}
        <span className="min-w-0 flex-1 truncate font-mono text-xs">
          {request.method} {shortUrl(request.url)}
        </span>
        {request.duration !== null && <span className="shrink-0 text-xs text-muted tabular-nums">{Math.round(request.duration)} ms</span>}
      </>
    )
  }
  if (entry.kind === 'comment') {
    return (
      <>
        <span className="shrink-0 font-medium">{entry.remark.author}</span>
        <span className="min-w-0 truncate">{entry.remark.isEmoji ? 'reacted' : entry.remark.text}</span>
      </>
    )
  }
  return null
}

function LineMenu({ entry, sessionId, onCopyLink }: Pick<LineProps, 'entry' | 'onCopyLink'> & { sessionId: string }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const [isOpened, setIsOpened] = useState(false)
  const event = entry.kind === 'event' ? entry.event : null
  return (
    <Menu
      align="end"
      trigger={
        <IconButton size="sm" label="More" icon={<Ellipsis size={14} aria-hidden />} onPointerDown={() => setIsOpened(true)} onFocus={() => setIsOpened(true)} />
      }
    >
      {onCopyLink && <MenuItem onSelect={onCopyLink}>Copy link to this moment</MenuItem>}
      {event && (
        <>
          <MenuItem onSelect={() => void navigate({ href: newInsightLink(teamId, trend(event.event)) })}>Open in insights</MenuItem>
          <MenuLink link={{ to: '/project/$teamId/activity/explore', params: { teamId }, search: { event: event.event } }}>Show such events</MenuLink>
          {event.event === '$exception' && isOpened && <IssueLink sessionId={sessionId} event={event} />}
        </>
      )}
    </Menu>
  )
}

const trend = (event: string) => ({ kind: 'TrendsQuery', series: [{ kind: 'EventsNode', event, name: event, math: 'total' }] })

/** Which issue it is stands in the properties, which are only asked for once somebody opens the menu. */
function IssueLink({ sessionId, event }: { sessionId: string; event: SessionEvent }) {
  const teamId = useTeamId()
  const properties = useQuery(eventPropertiesQuery(teamId, sessionId, event))
  const issue = properties.data?.$exception_issue_id
  if (typeof issue !== 'string') return null
  return <MenuLink link={{ to: '/project/$teamId/error_tracking/$issueId', params: { teamId, issueId: issue } }}>Open the issue</MenuLink>
}

function Details({ entry, sessionId }: { entry: Entry; sessionId: string | undefined }) {
  if (entry.kind === 'event' && sessionId !== undefined) return <EventDetails sessionId={sessionId} event={entry.event} />
  if (entry.kind === 'console') return <Code label="Message" value={[entry.line.text, ...entry.line.trace].join('\n')} />
  if (entry.kind === 'network') return <RequestDetails request={entry.request} />
  if (entry.kind === 'comment') {
    return <p className="wrap-anywhere whitespace-pre-wrap">{entry.remark.text}</p>
  }
  return null
}

export function RequestDetails({ request: { url, kind, bytes, details } }: { request: NetworkRequest }) {
  return <Code label="Request" value={{ url, ...(kind && { kind }), ...(bytes !== null && { bytes }), ...details }} />
}

function EventDetails({ sessionId, event }: { sessionId: string; event: SessionEvent }) {
  const teamId = useTeamId()
  const properties = useQuery(eventPropertiesQuery(teamId, sessionId, event))
  if (properties.isError) return <Banner tone="danger">{properties.error.message}</Banner>
  if (!properties.data) return <p className="p-2 text-muted">Loading…</p>
  return (
    <div className="max-h-96 overflow-auto">
      <PropertiesTable tools label={`Properties of ${eventLabel(event.event)}`} kind="event" event={event.event} properties={properties.data} />
    </div>
  )
}

function Code({ label, value }: { label: string; value: unknown }) {
  return (
    <div className="[&_pre]:max-h-64">
      <CodeBlock label={label} code={typeof value === 'string' ? value : JSON.stringify(value, null, 2)} />
    </div>
  )
}
