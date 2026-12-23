import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { useMemo, useState } from 'react'

import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { formatCompact, formatDateTime } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { consoleQuery, eventPropertiesQuery, MAX_ENTRIES, personQuery, type Recording, type SessionEvent, sessionEventsQuery } from '../api'
import { shortUrl } from '../format'
import type { PlayerState } from './controller'
import { LogList } from './log-list'
import { type ConsoleLine, consoleLines, type NetworkRequest, networkRequests } from './logs'

interface SideProps {
  teamId: number
  timezone: string
  recording: Recording
  state: PlayerState
  start: number
  onSeek: (time: number) => void
}

type TabName = 'events' | 'console' | 'network' | 'person'

const PARTLY = <p className="mb-2 text-xs text-muted">Only of what is loaded so far.</p>

export function Side(props: SideProps) {
  const { state } = props
  const [tab, setTab] = useState<TabName>('events')
  const recorded = useRecorded(props)
  return (
    <div className="min-w-0 rounded-lg border border-line bg-surface px-3 pb-3">
      <Tabs<TabName>
        label="What happened"
        value={tab}
        onChange={setTab}
        tabs={[
          { value: 'events', label: 'Events', content: <Events {...props} /> },
          {
            value: 'console',
            label: recorded.consoleLabel,
            content: state.isComplete ? recorded.console : <WholeConsole {...props} />,
          },
          { value: 'network', label: recorded.networkLabel, content: recorded.network },
          { value: 'person', label: 'Person', content: <Person {...props} /> },
        ]}
      />
    </div>
  )
}

/** For people without an account: only what is in the recording itself. */
export function SharedSide(props: Pick<SideProps, 'state' | 'start' | 'onSeek'>) {
  const [tab, setTab] = useState<'console' | 'network'>('console')
  const recorded = useRecorded(props)
  return (
    <div className="min-w-0 rounded-lg border border-line bg-surface px-3 pb-3">
      <Tabs<typeof tab>
        label="What happened"
        value={tab}
        onChange={setTab}
        tabs={[
          { value: 'console', label: recorded.consoleLabel, content: recorded.console },
          { value: 'network', label: recorded.networkLabel, content: recorded.network },
        ]}
      />
    </div>
  )
}

/** What the player has loaded of the console and the network. */
function useRecorded({ state, start, onSeek }: Pick<SideProps, 'state' | 'start' | 'onSeek'>) {
  const lines = useMemo(() => consoleLines(state.items), [state.items])
  const requests = useMemo(() => networkRequests(state.items), [state.items])
  const list = { time: state.time, start, isPlaying: state.isPlaying, onSeek }
  return {
    consoleLabel: <Count label="Console" count={lines.filter(({ level }) => level === 'error').length} />,
    console: (
      <>
        {!state.isComplete && PARTLY}
        <Console lines={lines} {...list} />
      </>
    ),
    networkLabel: <Count label="Network" count={requests.filter(isFailed).length} />,
    network: (
      <>
        {!state.isComplete && PARTLY}
        <Network requests={requests} {...list} />
      </>
    ),
  }
}

/** The server has the messages of parts that the player has not loaded, but not where they came from. */
function WholeConsole({ teamId, recording, state, start, onSeek }: SideProps) {
  const [search, setSearch] = useState('')
  const found = useQuery({ ...consoleQuery(teamId, recording.id, useSettled(search.trim())), placeholderData: keepPreviousData })
  const lines = useMemo(
    () => (found.data ?? []).map(({ time, level, message }, id): ConsoleLine => ({ id, time, level, text: message, trace: [] })),
    [found.data],
  )
  if (found.isPending) return <LoadingState label="Loading messages…" />
  if (found.isError) return <ErrorState error={found.error} onRetry={() => void found.refetch()} />
  return (
    <>
      <OnlyFirst count={lines.length} what="messages" />
      <Console lines={lines} time={state.time} start={start} isPlaying={state.isPlaying} onSeek={onSeek} onSearch={setSearch} />
    </>
  )
}

function OnlyFirst({ count, what }: { count: number; what: string }) {
  return count >= MAX_ENTRIES && <Banner>{`Only the first ${formatCompact(count)} ${what} are here.`}</Banner>
}

function Count({ label, count }: { label: string; count: number }) {
  return (
    <span className="flex items-center gap-1.5">
      {label}
      {count > 0 && (
        <Badge tone="danger">
          {formatCompact(count)}
          <span className="sr-only"> errors</span>
        </Badge>
      )}
    </span>
  )
}

type ListProps = { time: number; start: number; isPlaying: boolean; onSeek: (time: number) => void }

const NAMES: Record<string, string> = {
  $pageview: 'Page view',
  $pageleave: 'Page left',
  $autocapture: 'Click or input',
  $exception: 'Error',
  $rageclick: 'Rage click',
  $screen: 'Screen',
  $identify: 'Identified',
}
const eventTime = ({ time }: { time: number }) => time
const eventText = ({ event, text, url }: SessionEvent) => `${event} ${NAMES[event] ?? ''} ${text} ${url}`

function Events({ teamId, recording, state, start, onSeek }: SideProps) {
  const events = useQuery(sessionEventsQuery(teamId, recording))
  if (events.isPending) return <LoadingState label="Loading events…" />
  if (events.isError) return <ErrorState error={events.error} onRetry={() => void events.refetch()} />
  return (
    <>
      <OnlyFirst count={events.data.length} what="events" />
      <LogList
        label="Events"
        entries={events.data}
        timeOf={eventTime}
        textOf={eventText}
        time={state.time}
        start={start}
        isPlaying={state.isPlaying}
        onSeek={onSeek}
        empty="No events in this session"
        row={({ event, text, url }) => (
          <>
            <span className={event === '$exception' ? 'shrink-0 font-medium text-danger' : 'shrink-0 font-medium'}>
              {NAMES[event] ?? event}
            </span>
            <span className="min-w-0 truncate text-xs text-muted">{text || shortUrl(url)}</span>
          </>
        )}
        details={(event) => <Properties teamId={teamId} sessionId={recording.id} event={event} />}
      />
    </>
  )
}

function Properties({ teamId, sessionId, event }: { teamId: number; sessionId: string; event: SessionEvent }) {
  const properties = useQuery(eventPropertiesQuery(teamId, sessionId, event))
  if (properties.isError) return <Banner tone="danger">{properties.error.message}</Banner>
  return <Code label="Properties" value={properties.data ?? 'Loading…'} />
}

function Code({ label, value }: { label: string; value: unknown }) {
  return (
    <div className="[&_pre]:max-h-64">
      <CodeBlock label={label} code={typeof value === 'string' ? value : JSON.stringify(value, null, 2)} />
    </div>
  )
}

const LEVELS = [
  { value: 'all', label: 'All' },
  { value: 'warn', label: 'Warnings and errors' },
  { value: 'error', label: 'Errors' },
] as const
const lineText = ({ text }: ConsoleLine) => text

function Console({ lines, ...list }: ListProps & { lines: ConsoleLine[]; onSearch?: (text: string) => void }) {
  const [level, setLevel] = useState<(typeof LEVELS)[number]['value']>('all')
  const shown = useMemo(
    () => lines.filter((line) => level === 'all' || line.level === 'error' || line.level === level),
    [lines, level],
  )
  return (
    <LogList
      {...list}
      label="Console"
      entries={shown}
      timeOf={eventTime}
      textOf={lineText}
      empty="No console messages were recorded"
      filter={<Select inline aria-label="Level" options={LEVELS} value={level} onChange={setLevel} />}
      row={({ level: kind, text }) => (
        <>
          {kind !== 'info' && <Badge tone={kind === 'error' ? 'danger' : 'warning'}>{kind}</Badge>}
          <span className="min-w-0 truncate font-mono text-xs">{text}</span>
        </>
      )}
      details={({ text, trace }) => <Code label="Message" value={[text, ...trace].join('\n')} />}
    />
  )
}

const isFailed = ({ status }: NetworkRequest) => status !== null && status >= 400
const requestText = ({ method, url, status }: NetworkRequest) => `${method} ${url} ${status ?? ''}`

function Network({ requests, ...list }: ListProps & { requests: NetworkRequest[] }) {
  return (
    <LogList
      {...list}
      label="Network"
      entries={requests}
      timeOf={eventTime}
      textOf={requestText}
      empty="No requests were recorded"
      row={(request) => (
        <>
          {request.status !== null && <Badge {...(isFailed(request) && { tone: 'danger' })}>{request.status}</Badge>}
          <span className="min-w-0 flex-1 truncate font-mono text-xs">
            {request.method} {shortUrl(request.url)}
          </span>
          {request.duration !== null && (
            <span className="shrink-0 text-xs text-muted tabular-nums">{Math.round(request.duration)} ms</span>
          )}
        </>
      )}
      details={({ url, kind, bytes, details }) => (
        <Code label="Request" value={{ url, ...(kind && { kind }), ...(bytes !== null && { bytes }), ...details }} />
      )}
    />
  )
}

function Person({ teamId, timezone, recording }: SideProps) {
  const person = useQuery({ ...personQuery(teamId, recording.person_id ?? ''), enabled: recording.person_id !== null })
  if (recording.person_id !== null && person.isPending) return <LoadingState label="Loading person…" />
  if (person.isError) return <ErrorState error={person.error} onRetry={() => void person.refetch()} />
  const known = person.data
  const id = known ? { person: known.uuid } : { distinct_id: recording.distinct_id }
  const facts = {
    'Distinct ID': recording.distinct_id,
    ...(known && { 'First seen': formatDateTime(known.created_at, timezone) }),
    Source: recording.snapshot_source,
  }
  return (
    <div className="flex flex-col gap-3">
      <h2 className="text-base font-semibold wrap-anywhere">{known?.name || recording.distinct_id}</h2>
      <dl className="grid grid-cols-[6rem_1fr] gap-y-1">
        {Object.entries(facts).map(([name, value]) => (
          <div key={name} className="contents">
            <dt className="text-muted">{name}</dt>
            <dd className="wrap-anywhere">{value}</dd>
          </div>
        ))}
      </dl>
      <div className="flex flex-wrap gap-2">
        {known && (
          <LinkButton size="sm" to="/project/$teamId/persons/$personId" params={{ teamId, personId: known.uuid }}>
            Open person
          </LinkButton>
        )}
        <LinkButton size="sm" to="/project/$teamId/replay" params={{ teamId }} search={{ ...id, from: 'all' }}>
          All recordings of this person
        </LinkButton>
      </div>
      {known ? (
        <Code label="Properties" value={known.properties} />
      ) : (
        <EmptyState title="No profile">Nothing more is known about this person.</EmptyState>
      )}
    </div>
  )
}
