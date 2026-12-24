import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ArrowLeft, CirclePlay, Ellipsis, Link2, Video } from 'lucide-react'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'

import { useMutation } from '@/api/mutation'
import { ApiError } from '@/api/request'
import { useCurrentProject } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { DateRangePicker } from '@/components/date-range-picker'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import type { PropertyFilter } from '@/components/property-filter'
import { SceneHeader } from '@/components/scene'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { PersonName } from '@/features/persons/person-card'
import { type PlayedRecording, RecordingDialog } from '@/features/replay/recording-dialog'
import { RecordingsFor } from '@/features/replay/recordings-list'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { describeDateRange } from '@/lib/date-range'
import { stringifySearch } from '@/lib/search'
import { useSettled } from '@/lib/use-settled'

import {
  changeIssues,
  eventQuery,
  eventsQuery,
  type IssueChange,
  type IssueDetail,
  type IssueEvent,
  issueQuery,
  type IssueScope,
  numbersQuery,
  refreshIssues,
  renameIssue,
} from './api'
import { ExceptionCard } from './exception-card'
import { IssuePanel } from './issue-panel'
import { LIST_MEMORY, ReloadButton } from './issues-page'
import { AssigneeMenu, RuntimeIcon, SeverityMenu, StatusMenu } from './parts'
import { Preview } from './preview'
import type { IssueSearch } from './routes'
import { DEFAULT_FROM, rangeOf, ScopeFilters, scopeOf } from './scope-bar'
import { SplitPane } from './split-pane'
import { readExceptions } from './stack'
import { SuppressDialog } from './suppress-dialog'
import { WideDialog } from './wide-dialog'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking/$issueId')

export function IssuePage() {
  const { team } = useCurrentProject()
  const { issueId } = route.useParams()
  const issue = useQuery(issueQuery(team.id, issueId))
  useRecent('error_tracking_issue', issueId, issue.data ? issue.data.name || 'Unknown error' : '')
  if (issue.error && !issue.data) {
    const isMissing = issue.error instanceof ApiError && [400, 404].includes(issue.error.status)
    return (
      <ErrorState
        isPage
        error={issue.error}
        {...(isMissing ? { title: 'There is no such issue' } : { onRetry: () => void issue.refetch() })}
      />
    )
  }
  if (!issue.data) return <LoadingState />
  // Everything on it belongs to one issue: what was picked, undone and typed.
  return <Issue key={issue.data.id} issue={issue.data} />
}

const narrow = () => window.matchMedia('(max-width: 1023px)')

/** Without room for two halves beside each other. */
const useIsNarrow = () =>
  useSyncExternalStore(
    (listener) => {
      const media = narrow()
      media.addEventListener('change', listener)
      return () => media.removeEventListener('change', listener)
    },
    () => narrow().matches,
  )

type View = Pick<IssueSearch, 'date_from' | 'date_to' | 'filters' | 'any'>

function Issue({ issue }: { issue: IssueDetail }) {
  const { team } = useCurrentProject()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const isNarrow = useIsNarrow()
  // What the charts have changed, newest last.
  const [undo, setUndo] = useState<readonly View[]>([])
  const [suppressing, setSuppressing] = useState(false)
  const go = (change: IssueSearch) => void navigate({ search: (before) => ({ ...before, ...change }), replace: true })

  const scope: IssueScope = { ...scopeOf(search), search: search.search ?? '' }
  const numbers = useQuery(numbersQuery(team.id, issue.id, scope))
  const events = useInfiniteQuery(eventsQuery(team.id, issue.id, scope, search.recorded ?? false))
  const rows = events.data?.pages.flatMap(({ results }) => results)
  const listed = rows?.find(({ uuid }) => uuid === search.event)
  const named = useQuery({
    ...eventQuery(team.id, issue.id, search.event ?? '', search.at),
    // It can be on a later page, or outside of the time and filters.
    enabled: search.event !== undefined && rows !== undefined && !listed,
  })
  const event = listed ?? named.data ?? (named.isLoading ? undefined : rows?.[0])

  const view: View = { date_from: search.date_from, date_to: search.date_to, filters: search.filters, any: search.any }
  const byChart = (change: View) => {
    setUndo((before) => [...before, view])
    go(change)
  }
  const onFilter = (property: string, value: string | null) => {
    const others = (search.filters ?? []).filter(({ type, key }) => type !== 'event' || key !== property)
    const filter: PropertyFilter =
      value === null
        ? { type: 'event', key: property, operator: 'is_not_set' }
        : { type: 'event', key: property, operator: 'exact', value: [value] }
    byChart({ filters: [...others, filter] })
  }
  const last = undo.at(-1)
  const preview = (
    <Preview
      issue={issue}
      scope={scope}
      numbers={numbers.data}
      error={numbers.error}
      onRetry={() => void numbers.refetch()}
      onRange={(date_from, date_to) => byChart({ date_from, date_to })}
      onFilter={onFilter}
      onUndo={
        last &&
        (() => {
          setUndo(undo.slice(0, -1))
          go(last)
        })
      }
    />
  )
  const list = (
    <Exceptions
      search={search}
      onChange={go}
      rows={rows}
      selected={isNarrow && search.event === undefined ? undefined : event?.uuid}
      events={{
        error: events.error,
        isLoading: events.isFetching,
        hasMore: events.hasNextPage,
        isLoadingMore: events.isFetchingNextPage,
        reload: () => void Promise.all([events.refetch(), numbers.refetch()]),
        more: () => void events.fetchNextPage(),
      }}
      onPick={({ uuid, timestamp }) => go({ event: uuid, at: timestamp })}
    />
  )
  const card = event ? (
    <ExceptionCard
      event={event}
      tab={search.tab ?? 'stack'}
      onTab={(tab) => go({ tab: tab === 'stack' ? undefined : tab })}
      place={isSame(event.timestamp, issue.first_seen) ? 'First' : isSame(event.timestamp, numbers.data?.last_seen) ? 'Last' : undefined}
      onOnlyRecorded={() => go({ recorded: true, event: undefined, at: undefined })}
      back={
        isNarrow && (
          <IconButton
            size="sm"
            label="Back to the exceptions"
            icon={<ArrowLeft size={14} aria-hidden />}
            onClick={() => go({ event: undefined, at: undefined })}
          />
        )
      }
    />
  ) : events.error && !rows ? (
    <ErrorState error={events.error} onRetry={() => void events.refetch()} />
  ) : rows && !named.isLoading ? (
    <EmptyState title="No exception to show">Choose a longer time or take filters away.</EmptyState>
  ) : (
    <LoadingState />
  )
  // Names can be changed, and rules look at what the app sent.
  const thrown = event && readExceptions(event.properties)[0]
  const original = { id: issue.id, name: thrown?.type ?? issue.name, description: thrown?.value ?? issue.description }

  return (
    <>
      <Header issue={issue} onSuppressed={() => setSuppressing(true)} />
      <IssuePanel issue={issue} lastSeen={numbers.data?.last_seen} onSuppressSimilar={() => setSuppressing(true)} />
      {isNarrow ? (
        <div className="flex flex-col rounded-lg border border-line bg-surface">
          {search.event === undefined ? (
            <>
              {preview}
              {list}
            </>
          ) : (
            <div className="flex h-[calc(100dvh-9rem)] min-h-112 flex-col">{card}</div>
          )}
        </div>
      ) : (
        <SplitPane
          left={
            <>
              {preview}
              {list}
            </>
          }
          right={card}
        />
      )}
      {/* Made anew each time, so that it starts with the exception that is open. */}
      {suppressing && <SuppressDialog open issue={original} onClose={() => setSuppressing(false)} />}
    </>
  )
}

/** The server keeps more digits for one of them. */
const isSame = (a: string, b: string | null | undefined) => b != null && Math.abs(Date.parse(a) - Date.parse(b)) < 1000

function Header({ issue, onSuppressed }: { issue: IssueDetail; onSuppressed: () => void }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [watching, setWatching] = useState(false)
  const change = useMutation({
    mutationFn: (next: IssueChange) => changeIssues(team.id, [issue.id], next),
    onSuccess: async (_, next) => {
      await refreshIssues(client, team.id)
      if ('status' in next && next.status === 'suppressed') onSuppressed()
    },
    onError: (error) => toast.error('Could not change the issue', error.message),
  })
  const rename = async (body: { name?: string; description?: string }) => {
    await renameIssue(team.id, issue.id, body)
    await refreshIssues(client, team.id)
  }
  const isResolved = issue.status === 'resolved'
  const name = issue.name || 'Unknown error'
  return (
    <>
      <SceneHeader
        name={name}
        onRename={(next) => rename({ name: next })}
        description={issue.description}
        onDescribe={(description) => rename({ description })}
        back={
          <BackLink to="/project/$teamId/error_tracking" memoryKey={LIST_MEMORY}>
            Issues
          </BackLink>
        }
        actions={
          <>
            <AssigneeMenu size="md" value={issue.assignee} disabled={change.isPending} onChange={(assignee) => change.mutate({ assignee })} />
            <SeverityMenu size="md" value={issue.severity} disabled={change.isPending} onChange={(severity) => change.mutate({ severity })} />
            <StatusMenu size="md" value={issue.status} disabled={change.isPending} onChange={(status) => change.mutate({ status })} />
            <Button icon={<Video size={14} aria-hidden />} onClick={() => setWatching(true)}>
              View recordings
            </Button>
            <StarButton type="error_tracking_issue" ref={issue.id} name={name} href={`/project/${team.id}/error_tracking/${issue.id}`} />
            <Button
              variant={isResolved ? 'secondary' : 'primary'}
              loading={change.isPending}
              onClick={() => change.mutate({ status: isResolved || issue.status === 'suppressed' ? 'active' : 'resolved' })}
            >
              {isResolved ? 'Reopen' : issue.status === 'suppressed' ? 'Unsuppress' : 'Resolve'}
            </Button>
          </>
        }
      />
      {issue.status === 'suppressed' && (
        <div className="mb-3">
          <Banner tone="warning">New exceptions of this issue are dropped and not stored.</Banner>
        </div>
      )}
      <WideDialog open={watching} onClose={() => setWatching(false)} title={`Recordings with ${name}`}>
        <RecordingsFor filter={{ issue: issue.id }} />
      </WideDialog>
    </>
  )
}

interface ExceptionsProps {
  search: IssueSearch
  onChange: (change: IssueSearch) => void
  rows: IssueEvent[] | undefined
  selected: string | undefined
  events: {
    error: Error | null
    isLoading: boolean
    hasMore: boolean
    isLoadingMore: boolean
    reload: () => void
    more: () => void
  }
  onPick: (event: IssueEvent) => void
}

const LONGER = ['-24h', '-7d', '-30d', '-90d', '-180d', 'all']

/** The next longer time that ends now. Null if all of it is shown already. */
const longerThan = (from: string, to: string | undefined) =>
  to !== undefined ? '-30d' : (LONGER[LONGER.indexOf(from) + 1] ?? (from === 'all' ? null : 'all'))

/** The lower part of the left side: the filters, and every exception that they leave. */
function Exceptions({ search, onChange, rows, selected, events, onPick }: ExceptionsProps) {
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim(), 400)
  const [playing, setPlaying] = useState<PlayedRecording | null>(null)
  const change = useRef(onChange)
  useEffect(() => {
    change.current = onChange
  })
  useEffect(() => change.current({ search: settled || undefined }), [settled])

  const longer = longerThan(search.date_from ?? DEFAULT_FROM, search.date_to)
  const hasFilters = [search.search, search.filters, search.external, search.recorded].some((one) => one !== undefined)
  return (
    <section aria-label="Exceptions" className="flex min-h-0 flex-1 flex-col">
      <div role="group" aria-label="Filters" className="flex shrink-0 flex-col gap-2 border-b border-line p-2">
        <div className="flex flex-wrap items-center gap-2">
          <ReloadButton isLoading={events.isLoading} onReload={events.reload} label="Reload exceptions" />
          <DateRangePicker
            value={rangeOf(search)}
            onChange={({ date_from, date_to }) => onChange({ date_from: date_from ?? undefined, date_to: date_to ?? undefined })}
          />
          <div className="min-w-40 flex-1">
            <Input type="search" aria-label="Search exceptions" placeholder="Search" value={text} onValueChange={setText} />
          </div>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            aria-pressed={search.recorded ?? false}
            variant={search.recorded ? 'primary' : 'secondary'}
            icon={<Video size={14} aria-hidden />}
            onClick={() => onChange({ recorded: search.recorded ? undefined : true })}
          >
            With recording
          </Button>
          <Switch
            label="Leave out internal and test users"
            checked={search.external ?? false}
            onChange={(external) => onChange({ external: external || undefined })}
          />
        </div>
        <ScopeFilters search={search} onChange={onChange} />
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {events.error && !rows ? (
          <ErrorState error={events.error} onRetry={events.reload} />
        ) : !rows ? (
          <LoadingState />
        ) : rows.length === 0 ? (
          <EmptyState
            title="No exceptions found"
            action={
              <span className="flex flex-wrap justify-center gap-2">
                {longer !== null && (
                  <Button onClick={() => onChange({ date_from: longer, date_to: undefined })}>
                    Show {describeDateRange({ date_from: longer, date_to: null }).toLowerCase()}
                  </Button>
                )}
                {hasFilters && (
                  <Button
                    onClick={() => {
                      setText('')
                      onChange({ search: undefined, filters: undefined, any: undefined, external: undefined, recorded: undefined })
                    }}
                  >
                    Remove filters
                  </Button>
                )}
              </span>
            }
          >
            None fits this time and these filters.
          </EmptyState>
        ) : (
          <>
            <ul aria-label="Exceptions">
              {rows.map((row) => (
                <ExceptionRow key={row.uuid} event={row} isSelected={row.uuid === selected} onPick={onPick} onPlay={setPlaying} />
              ))}
            </ul>
            <div className="flex flex-col items-center gap-1 p-3 text-xs text-muted">
              {events.error && <span className="text-danger">{events.error.message}</span>}
              {events.hasMore ? (
                <Button size="sm" loading={events.isLoadingMore} onClick={events.more}>
                  Load more
                </Button>
              ) : (
                'No more exceptions'
              )}
            </div>
          </>
        )}
      </div>
      <RecordingDialog recording={playing} onClose={() => setPlaying(null)} />
    </section>
  )
}

interface ExceptionRowProps {
  event: IssueEvent
  isSelected: boolean
  onPick: (event: IssueEvent) => void
  onPlay: (recording: PlayedRecording) => void
}

function ExceptionRow({ event, isSelected, onPick, onPlay }: ExceptionRowProps) {
  const [thrown] = readExceptions(event.properties)
  const type = thrown?.type ?? 'Unknown error'
  const copyLink = () => {
    const search = stringifySearch({ event: event.uuid, at: event.timestamp })
    void copyText(`${window.location.origin}${window.location.pathname}${search}`).then(
      () => toast.success('Link copied'),
      () => toast.error('Could not copy', 'Open the exception and copy the address of the page.'),
    )
  }
  return (
    <li
      className={cx(
        'relative flex items-start gap-2 border-b border-line py-1.5 pr-1 pl-3',
        isSelected ? 'bg-accent-soft before:absolute before:inset-y-0 before:left-0 before:w-0.5 before:bg-accent' : 'hover:bg-sunken/60',
      )}
    >
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="flex min-w-0 items-center gap-1.5">
          <RuntimeIcon library={event.properties.$lib} />
          {/* It covers the row. What else can be pressed lies above it. */}
          <button
            type="button"
            aria-pressed={isSelected}
            onClick={() => onPick(event)}
            className="min-w-0 truncate rounded-sm text-left font-medium after:absolute after:inset-0"
          >
            {type}
          </button>
        </span>
        <span title={thrown?.value} className="truncate text-xs text-muted">
          {thrown?.value}
        </span>
      </span>
      <span className="relative z-1 flex max-w-40 min-w-0 flex-col items-end text-xs">
        <PersonName person={{ distinctId: event.distinct_id, ...(event.person_id !== null && { id: event.person_id }) }} />
        <span className="text-muted">
          <TimeAgo value={event.timestamp} />
        </span>
      </span>
      <span className="relative z-1">
        <Menu align="end" trigger={<IconButton size="sm" label="More" icon={<Ellipsis size={14} aria-hidden />} />}>
          <MenuItem
            icon={<CirclePlay size={14} aria-hidden />}
            disabled={!event.has_recording}
            onSelect={() => event.session_id && onPlay({ sessionId: event.session_id, at: event.timestamp })}
          >
            View recording
          </MenuItem>
          <MenuItem icon={<Link2 size={14} aria-hidden />} onSelect={copyLink}>
            Copy link to this exception
          </MenuItem>
        </Menu>
      </span>
    </li>
  )
}
