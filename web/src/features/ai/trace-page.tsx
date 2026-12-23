import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { CodeBlock } from '@/components/code-block'
import { PageHeader, Panel } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { cx } from '@/lib/cx'
import { PersonName } from '@/features/persons/person-name'
import { formatDateTime, plural } from '@/lib/format'

import { eventQuery, eventsQuery, type TraceDetail, type TraceEvent, traceQuery } from './api'
import { formatCost, formatSeconds, formatTokens } from './format'
import { type Message, parsed, type Part, readMessages } from './messages'
import { toTree } from './tree'

const route = getRouteApi('/signed-in/project/$teamId/ai/traces/$traceId')

const KINDS: Record<string, string> = {
  $ai_generation: 'Generation',
  $ai_embedding: 'Embedding',
  $ai_span: 'Span',
  $ai_trace: 'Trace',
}

export function TracePage() {
  const { team } = useCurrentProject()
  const { traceId } = route.useParams()
  const { event: picked } = route.useSearch()
  const trace = useQuery(traceQuery(team.id, traceId))
  const { data } = trace
  return (
    <>
      <PageHeader
        title={data?.trace.name || traceId}
        back={
          <Link to="/project/$teamId/ai" params={{ teamId: team.id }} search={{ view: 'traces' }} className="hover:underline">
            AI observability
          </Link>
        }
        description={data && <Summary teamId={team.id} detail={data} timezone={team.timezone} />}
      />
      {trace.error && <ErrorState error={trace.error} onRetry={() => void trace.refetch()} />}
      {trace.isPending && <LoadingState />}
      {data && <Detail teamId={team.id} timezone={team.timezone} detail={data} picked={picked} />}
    </>
  )
}

function Summary({ teamId, detail: { trace }, timezone }: { teamId: number; detail: TraceDetail; timezone: string }) {
  const parts = [
    formatDateTime(trace.started_at, timezone),
    formatCost(trace.cost),
    `${formatTokens(trace.input_tokens)} → ${formatTokens(trace.output_tokens)} tokens`,
    formatSeconds(trace.latency),
    plural(trace.generations, 'call'),
  ]
  return <span className="tabular-nums wrap-anywhere">{parts.join(' · ')} · <PersonName teamId={teamId} distinctId={trace.distinct_id} /></span>
}

function Detail({ teamId, timezone, detail, picked }: { teamId: number; timezone: string; detail: TraceDetail; picked: string | undefined }) {
  const rows = toTree(detail.events)
  const root = detail.events.find(({ event }) => event === '$ai_trace')
  const first = rows.find(({ event }) => event.event === '$ai_generation') ?? rows[0]
  const selected = detail.events.find(({ uuid }) => uuid === picked) ?? first?.event ?? root
  return (
    <div className="flex flex-col gap-4">
      {detail.is_cut && <Banner tone="warning">This trace has more events than can be shown. These are the first ones.</Banner>}
      <div className="grid items-start gap-4 lg:grid-cols-[minmax(16rem,22rem)_minmax(0,1fr)]">
        <Panel title="Steps" flush>
          <ol aria-label="Steps" className="max-h-[70vh] overflow-y-auto p-1">
            {root && <Step row={root} depth={0} isSelected={selected === root} />}
            {rows.map(({ event, depth }) => (
              <Step key={event.uuid} row={event} depth={root ? depth + 1 : depth} isSelected={selected === event} />
            ))}
          </ol>
        </Panel>
        {selected && <Event key={selected.uuid} teamId={teamId} timezone={timezone} row={selected} />}
      </div>
      <Feedback teamId={teamId} traceId={detail.trace.id} />
    </div>
  )
}

const describe = (row: TraceEvent) => row.name || row.model || KINDS[row.event] || row.event

function Step({ row, depth, isSelected }: { row: TraceEvent; depth: number; isSelected: boolean }) {
  return (
    <li>
      <Link
        from="/project/$teamId/ai/traces/$traceId"
        to="."
        search={{ event: row.uuid }}
        replace
        aria-current={isSelected ? 'true' : undefined}
        // Deep ones stay readable.
        style={{ paddingLeft: `${0.5 + Math.min(depth, 12) * 0.875}rem` }}
        className={cx('flex flex-col rounded-sm py-1 pr-2 hover:bg-sunken', isSelected && 'bg-accent-soft')}
      >
        <span className="flex items-center gap-2">
          <span className="min-w-0 flex-1 truncate font-medium">{describe(row)}</span>
          {row.is_error && <Badge tone="danger">Error</Badge>}
        </span>
        <span className="truncate text-xs text-muted tabular-nums">
          {[
            KINDS[row.event] ?? row.event,
            row.latency !== null && formatSeconds(row.latency),
            row.cost !== null && formatCost(row.cost),
          ]
            .filter(Boolean)
            .join(' · ')}
        </span>
      </Link>
    </li>
  )
}

/** Shown as messages, so not again as JSON. */
const SHOWN = new Set(['$ai_input', '$ai_output', '$ai_output_choices', '$ai_input_state', '$ai_output_state'])

function Event({ teamId, timezone, row }: { teamId: number; timezone: string; row: TraceEvent }) {
  const event = useQuery(eventQuery(teamId, row.uuid))
  const properties = event.data?.properties ?? {}
  const facts: [string, string][] = [
    ['Time', formatDateTime(row.timestamp, timezone)],
    ['Model', [row.model, row.provider].filter(Boolean).join(' · ')],
    ['Cost', row.cost === null ? '' : formatCost(row.cost)],
    ['Tokens', row.input_tokens === null ? '' : `${formatTokens(row.input_tokens)} input, ${formatTokens(row.output_tokens)} output`],
    ['Latency', row.latency === null ? '' : formatSeconds(row.latency)],
  ]
  const input = readMessages(properties.$ai_input, 'user')
  const output = readMessages(properties.$ai_output_choices ?? properties.$ai_output, 'assistant')
  const states = (
    [
      ['Input', properties.$ai_input_state],
      ['Output', properties.$ai_output_state],
    ] as const
  ).filter(([, value]) => value !== undefined && value !== null)
  const rest = Object.fromEntries(Object.entries(properties).filter(([key]) => !SHOWN.has(key)))
  return (
    <Panel title={describe(row)}>
      <div className="flex flex-col gap-4">
        <dl className="flex flex-wrap gap-x-6 gap-y-2">
          {facts
            .filter(([, value]) => value !== '')
            .map(([label, value]) => (
              <div key={label}>
                <dt className="text-xs text-muted">{label}</dt>
                <dd className="tabular-nums">{value}</dd>
              </div>
            ))}
        </dl>
        {row.is_error && (
          <Banner tone="danger">
            <span className="font-mono text-xs whitespace-pre-wrap wrap-anywhere">{row.error || 'Unknown error'}</span>
          </Banner>
        )}
        {event.error && <ErrorState error={event.error} onRetry={() => void event.refetch()} />}
        {event.isPending && <LoadingState />}
        {event.data && (
          <>
            <Conversation title="Input" messages={input} />
            <Conversation title="Output" messages={output} />
            {states.map(([title, value]) => (
              <Data key={title} title={title} value={value} />
            ))}
            {input.length + output.length + states.length === 0 && (
              <p className="text-muted">What was said is not in this event.</p>
            )}
            <details>
              <summary className="cursor-pointer text-muted">All other properties</summary>
              <div className="mt-2 [&_pre]:max-h-[60vh]">
                <CodeBlock code={JSON.stringify(rest, null, 2)} label="Properties" />
              </div>
            </details>
          </>
        )}
      </div>
    </Panel>
  )
}

const ROLES: Record<string, string> = { user: 'User', assistant: 'Assistant', model: 'Assistant', system: 'System', developer: 'System', tool: 'Tool' }

function Conversation({ title, messages }: { title: string; messages: Message[] }) {
  if (messages.length === 0) return null
  return (
    <section aria-label={title}>
      <h3 className="mb-1.5 font-semibold">{title}</h3>
      <ol className="flex flex-col gap-2">
        {messages.map(({ role, parts }, index) => (
          <li key={index} className={cx('rounded-md border border-line px-3 py-2', title === 'Output' ? 'bg-accent-soft' : 'bg-sunken')}>
            <p className="text-xs font-medium text-muted">{Object.hasOwn(ROLES, role) ? ROLES[role] : role}</p>
            {parts.map((part, at) => (
              <PartView key={at} part={part} />
            ))}
          </li>
        ))}
      </ol>
    </section>
  )
}

function PartView({ part }: { part: Part }) {
  switch (part.kind) {
    case 'text':
      return <p className="whitespace-pre-wrap wrap-anywhere">{part.text}</p>
    case 'thinking':
      return (
        <details>
          <summary className="cursor-pointer text-muted">Thinking</summary>
          <p className="whitespace-pre-wrap text-muted wrap-anywhere">{part.text}</p>
        </details>
      )
    case 'image':
      return <img src={part.url} alt="Sent with the message" className="my-1 max-h-64 rounded-sm" />
    case 'call':
      return <Data title={`Calls ${part.name || 'a tool'}`} value={part.data} />
    case 'result':
      return <Data title={part.name ? `Result of ${part.name}` : 'Result'} value={part.data} />
    case 'other':
      return <Data title="Data" value={part.data} />
  }
}

function Data({ title, value }: { title: string; value: unknown }) {
  const data = parsed(value)
  return (
    <div className="my-1">
      <p className="mb-1 font-medium">{title}</p>
      {typeof data === 'string' ? (
        <p className="whitespace-pre-wrap wrap-anywhere">{data}</p>
      ) : (
        <div className="[&_pre]:max-h-80">
          <CodeBlock code={JSON.stringify(data ?? null, null, 2)} label={title} />
        </div>
      )}
    </div>
  )
}

function Feedback({ teamId, traceId }: { teamId: number; traceId: string }) {
  const all = { date_from: 'all', date_to: null, offset: 0, trace_id: traceId }
  const feedback = useQuery(eventsQuery(teamId, { ...all, event: '$ai_feedback' }))
  const metrics = useQuery(eventsQuery(teamId, { ...all, event: '$ai_metric' }))
  const rows = [...(feedback.data?.results ?? []), ...(metrics.data?.results ?? [])]
  const error = feedback.error ?? metrics.error
  if (rows.length === 0 && !error) return null
  return (
    <Panel title="Feedback and metrics">
      {error ? (
        <ErrorState error={error} />
      ) : (
        <ul className="flex flex-col gap-1">
          {rows.map((row) => (
            <li key={row.uuid} className="wrap-anywhere">
              {row.text || <EmptyState title="Without a text" />}
            </li>
          ))}
        </ul>
      )}
    </Panel>
  )
}
