import { useQuery } from '@tanstack/react-query'
import { Copy, Download, MessagesSquare } from 'lucide-react'
import { type KeyboardEvent, type PointerEvent, useMemo, useRef } from 'react'

import { saveJson } from '@/charts/core/save-rows'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { EmptyState, ErrorState, LoadingState, Skeleton } from '@/components/states'
import { Switch } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { PersonName } from '@/features/persons/person-card'
import { copyText } from '@/lib/clipboard'
import { cx } from '@/lib/cx'
import { formatDateTime, plural } from '@/lib/format'
import { isBoolean, useStored } from '@/lib/stored'

import { type Session, type Trace, traceQuery, useAiList, usePreviews } from './api'
import { FilterRow } from './filter-row'
import { formatCost, formatSeconds } from './format'
import { shortId } from './lists'
import type { AiState } from './state'

const NARROW = 220
const isWidth = (value: unknown) => (typeof value === 'number' && value >= NARROW && value < 5000 ? value : undefined)

/** Conversations at the left, the one that is open at the right, as in a mail program. */
export function SessionsTab({ ai }: { ai: AiState }) {
  const { teamId, search, change } = ai
  const list = useAiList(teamId, 'sessions', ai.filters)
  const [width, setWidth] = useStored('ai-sessions-width', isWidth, 300)
  const box = useRef<HTMLDivElement>(null)
  const { rows } = list
  const picked = search.session
  const resize = (next: number) => setWidth(Math.round(Math.max(NARROW, Math.min(next, (box.current?.clientWidth ?? 1200) / 2))))

  return (
    <>
      <FilterRow ai={ai} />
      {list.error && !rows ? (
        <ErrorState error={list.error} onRetry={list.refetch} />
      ) : rows?.length === 0 && picked === undefined ? (
        <EmptyState icon={<MessagesSquare size={20} aria-hidden />} title="No sessions in this time">
          Calls belong to one when they have the property <code className="font-mono text-xs">$ai_session_id</code>.
        </EmptyState>
      ) : (
        <div ref={box} className="flex min-h-[60vh] flex-col rounded-lg border border-line bg-surface md:h-[calc(100vh-14rem)] md:flex-row" style={{ '--list': `${width}px` } as Record<string, string>}>
          {/* On phones there is room for one of the two. */}
          <div className={cx('min-h-0 overflow-y-auto md:block md:w-(--list) md:max-w-1/2 md:shrink-0', picked !== undefined && 'hidden')}>
            {rows ? (
              <ul aria-label="Sessions" className="flex flex-col p-1">
                {rows.map((row) => (
                  <SessionRow key={row.id} row={row} isPicked={row.id === picked} onPick={() => change({ session: row.id })} />
                ))}
              </ul>
            ) : (
              <LoadingState />
            )}
            {list.more.hasMore && (
              <div className="p-2">
                <Button size="sm" loading={list.more.isLoading} onClick={list.more.load}>
                  Load more sessions
                </Button>
              </div>
            )}
          </div>
          <Divider width={width} onResize={resize} />
          <div className={cx('min-h-0 min-w-0 flex-1 md:block md:overflow-y-auto', picked === undefined && 'hidden')}>
            {picked === undefined ? (
              <EmptyState icon={<MessagesSquare size={20} aria-hidden />} title="Select a session to view it" />
            ) : (
              <Conversation key={picked} ai={ai} id={picked} session={rows?.find(({ id }) => id === picked)} />
            )}
          </div>
        </div>
      )}
    </>
  )
}

function SessionRow({ row, isPicked, onPick }: { row: Session; isPicked: boolean; onPick: () => void }) {
  return (
    <li>
      <button
        type="button"
        onClick={onPick}
        aria-current={isPicked ? 'true' : undefined}
        className={cx('flex w-full flex-col gap-0.5 rounded-md px-2.5 py-2 text-left hover:bg-sunken', isPicked && 'bg-accent-soft')}
      >
        <span className="flex w-full items-center gap-2">
          <span className="min-w-0 flex-1 truncate font-medium" title={row.id}>
            {row.name || row.id}
          </span>
          {row.errors > 0 && <Badge tone="danger">{plural(row.errors, 'error')}</Badge>}
        </span>
        <span className="flex w-full gap-2 text-xs text-muted">
          <span className="min-w-0 flex-1 truncate">
            <PersonName plain person={{ distinctId: row.distinct_id }} />
          </span>
          <TimeAgo value={row.last_seen} />
        </span>
        <span className="truncate text-xs text-muted tabular-nums">
          {[plural(row.traces, 'trace'), formatSeconds(row.latency), formatCost(row.cost)].join(' · ')}
        </span>
      </button>
    </li>
  )
}

/** Between the two parts. Also moves with the arrow keys. */
function Divider({ width, onResize }: { width: number; onResize: (width: number) => void }) {
  const start = useRef<{ x: number; width: number } | null>(null)
  const move = (event: PointerEvent) => {
    if (start.current) onResize(start.current.width + event.clientX - start.current.x)
  }
  const onKeyDown = (event: KeyboardEvent) => {
    const by = event.key === 'ArrowLeft' ? -20 : event.key === 'ArrowRight' ? 20 : 0
    if (by === 0) return
    event.preventDefault()
    onResize(width + by)
  }
  return (
    <div
      role="separator"
      aria-label="Width of the list"
      aria-orientation="vertical"
      aria-valuenow={width}
      aria-valuemin={NARROW}
      tabIndex={0}
      onKeyDown={onKeyDown}
      onPointerDown={(event) => {
        event.preventDefault()
        start.current = { x: event.clientX, width }
        event.currentTarget.setPointerCapture(event.pointerId)
      }}
      onPointerMove={move}
      onPointerUp={() => (start.current = null)}
      onPointerCancel={() => (start.current = null)}
      className="hidden w-1 shrink-0 cursor-col-resize touch-none border-l border-line hover:bg-accent-soft md:block"
    />
  )
}

/** All traces of a session from the first to the last, each as a question and its answer. */
function Conversation({ ai, id, session }: { ai: AiState; id: string; session: Session | undefined }) {
  const { teamId, timezone, change } = ai
  const [onlyTalk, setOnlyTalk] = useStored('ai-only-talk', isBoolean, true)
  // The whole of it, also what is outside of the time of the list.
  const list = useAiList(teamId, 'traces', { date_from: 'all', date_to: null, session: id, sort: 'started', ascending: true })
  const traces = useMemo(() => list.rows ?? [], [list.rows])
  const said = usePreviews(teamId, 'traces', traces.map(({ id: trace }) => trace), 4000)
  const name = session?.name || traces.find(({ name: own }) => own !== '')?.name || id
  const person = session?.distinct_id ?? traces[0]?.distinct_id
  const cost = session?.cost ?? traces.reduce((sum, trace) => sum + trace.cost, 0)
  const turns = traces.map((trace) => ({ trace, input: said.byId.get(trace.id)?.input ?? '', output: said.byId.get(trace.id)?.output ?? '' }))
  const text = () => turns.map(({ input, output }) => [input && `user: ${input}`, output && `assistant: ${output}`].filter(Boolean).join('\n\n')).join('\n\n')
  return (
    <article aria-label={name} className="flex flex-col gap-4 p-4">
      <header className="flex flex-wrap items-start gap-2">
        <div className="min-w-0 flex-1">
          <div className="mb-1 md:hidden">
            <Button size="sm" onClick={() => change({ session: undefined })}>
              All sessions
            </Button>
          </div>
          <h2 className="text-base font-semibold wrap-anywhere">{name}</h2>
          <p className="flex flex-wrap gap-x-2 text-muted tabular-nums">
            {person !== undefined && <PersonName person={{ distinctId: person }} />}
            <span>{plural(session?.traces ?? traces.length, 'trace')}</span>
            <span>{formatCost(cost)}</span>
            {traces[0] && <span>{formatDateTime(traces[0].started_at, timezone)}</span>}
          </p>
        </div>
        <Switch label="Conversation only" checked={onlyTalk} onChange={setOnlyTalk} />
        <IconButton size="sm" label="Copy session ID" icon={<Copy size={14} aria-hidden />} onClick={() => void copyText(id).then(() => toast.success('Copied'))} />
        <Button size="sm" icon={<Copy size={14} aria-hidden />} disabled={said.isPending} onClick={() => void copyText(text()).then(() => toast.success('Copied'))}>
          Copy text
        </Button>
        <IconButton
          size="sm"
          label="Save as a JSON file"
          icon={<Download size={14} aria-hidden />}
          disabled={said.isPending}
          onClick={() => saveJson(`session ${id}`, { session_id: id, turns: turns.map(({ trace, ...rest }) => ({ ...trace, ...rest })) })}
        />
      </header>
      {list.error && <ErrorState error={list.error} onRetry={list.refetch} />}
      {!list.rows && !list.error && <LoadingState />}
      {list.rows?.length === 0 && <EmptyState title="This session has no traces" />}
      <ol aria-label="Turns" className="flex flex-col gap-5">
        {turns.map(({ trace, input, output }) => (
          <Turn key={trace.id} ai={ai} trace={trace} input={input} output={output} isPending={said.isPending} onlyTalk={onlyTalk} />
        ))}
      </ol>
      {list.more.hasMore && (
        <div>
          <Button loading={list.more.isLoading} onClick={list.more.load}>
            Load more traces
          </Button>
        </div>
      )}
    </article>
  )
}

interface TurnProps {
  ai: AiState
  trace: Trace
  input: string
  output: string
  isPending: boolean
  onlyTalk: boolean
}

function Turn({ ai: { teamId, timezone }, trace, input, output, isPending, onlyTalk }: TurnProps) {
  return (
    <li className="flex flex-col gap-2">
      {!onlyTalk && (
        <p className="border-b border-line pb-1 text-xs text-muted tabular-nums">
          {[trace.name || shortId(trace.id), formatDateTime(trace.started_at, timezone), plural(trace.generations, 'call'), formatSeconds(trace.latency), formatCost(trace.cost)].join(' · ')}
        </p>
      )}
      {isPending && input === '' && output === '' ? (
        <Skeleton className="h-10 w-2/3" />
      ) : (
        <>
          {input !== '' && <p className="max-w-[85%] self-end rounded-lg border border-line bg-accent-soft px-3 py-2 whitespace-pre-wrap wrap-anywhere">{input}</p>}
          {output !== '' && <p className="max-w-[85%] self-start rounded-lg border border-line bg-surface px-3 py-2 whitespace-pre-wrap wrap-anywhere">{output}</p>}
          {input === '' && output === '' && <p className="text-muted">What was said is not in this trace.</p>}
        </>
      )}
      {trace.errors > 0 && (onlyTalk ? <Badge tone="danger">{plural(trace.errors, 'error')}</Badge> : <Errors teamId={teamId} traceId={trace.id} />)}
      {!onlyTalk && trace.tools.length > 0 && <p className="font-mono text-xs text-muted wrap-anywhere">Tools: {trace.tools.join(', ')}</p>}
      <div>
        <LinkButton size="sm" variant="ghost" to="/project/$teamId/ai/traces/$traceId" params={{ teamId, traceId: trace.id }} search={{ show: onlyTalk ? 'thread' : undefined }}>
          Open full trace
        </LinkButton>
      </div>
    </li>
  )
}

/** What went wrong in a trace, with a way to all of it. */
function Errors({ teamId, traceId }: { teamId: number; traceId: string }) {
  const { data } = useQuery(traceQuery(teamId, traceId))
  const failed = data?.events.filter(({ is_error }) => is_error) ?? []
  return failed.slice(0, 5).map((event) => (
    <Banner key={event.uuid} tone="danger">
      <span className="font-mono text-xs wrap-anywhere">
        {event.name || event.model || event.event}: {event.error || 'Unknown error'}
      </span>
    </Banner>
  ))
}
