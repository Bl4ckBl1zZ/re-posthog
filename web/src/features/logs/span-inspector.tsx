import { useInfiniteQuery } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { CodeBlock, CopyButton } from '@/components/code-block'
import { EmptyState, ErrorState, Skeleton } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'

import { toSearch } from './actions'
import { type AttributeFilter, logsQuery, type Span } from './api'
import { type AttributeActions, AttributeList } from './attributes'
import { Segmented } from './controls'
import { formatLogTime, formatNanos, isSet } from './format'
import { kindOf } from './span-columns'
import { StatusBadge } from './span-list'
import { between } from './time-range'
import { colourOf, Dot } from './trace-rows'
import { toOperations } from './tree'
import { COLOURS } from './volume-chart'

const SCOPES = [
  { value: 'trace', label: 'Whole trace' },
  { value: 'span', label: 'This span' },
] as const
type Scope = (typeof SCOPES)[number]['value']

const QUERIES = ['db.query.text', 'db.statement', 'db.query', 'sql.query']
const PEERS = ['peer.service', 'server.address', 'net.peer.name', 'db.system.name', 'db.system']
const firstOf = (values: Record<string, string>, keys: string[]) => keys.map((key) => values[key]).find((value) => value !== undefined && value !== '')

type TabName = 'attributes' | 'query' | 'logs' | 'operations' | 'raw'

/** Everything about one span, next to the rows of its trace. */
export function SpanInspector({
  span,
  spans,
  services,
  timeZone,
  actions,
  marked,
  onMark,
}: {
  span: Span
  /** All of the trace. */
  spans: readonly Span[]
  services: readonly string[]
  timeZone: string
  actions: AttributeActions
  /** The operation whose spans stand out. */
  marked: string | null
  onMark: (operation: string | null) => void
}) {
  const [tab, setTab] = useState<TabName>('attributes')
  const query = firstOf(span.attributes, QUERIES)
  const peer = firstOf(span.attributes, PEERS)
  // Not each span has a query.
  const shown = tab === 'query' && query === undefined ? 'attributes' : tab
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col gap-1.5">
        <div className="flex flex-wrap items-center gap-2">
          <h3 className="min-w-0 text-base font-semibold wrap-anywhere">{span.name}</h3>
          <StatusBadge span={span} />
          <Badge>{kindOf(span)}</Badge>
        </div>
        <p className="flex flex-wrap items-center gap-1.5">
          <Dot colour={colourOf(services, span.service_name)} />
          {span.service_name || 'No service'}
          {peer !== undefined && peer !== span.service_name && <span className="text-muted">→ {peer}</span>}
        </p>
        <p className="text-xs text-muted tabular-nums">
          <span className="font-medium text-text">{formatNanos(span.duration_nano)}</span>
          {span.self_time_nano !== undefined && ` (${formatNanos(span.self_time_nano)} without its children)`} · {formatLogTime(span.timestamp, timeZone)} →{' '}
          {formatLogTime(span.end_time, timeZone).slice(11)}
        </p>
        <dl className="grid grid-cols-[auto_1fr] items-center gap-x-3 text-xs">
          {(
            [
              ['Span ID', span.span_id],
              ['Trace ID', span.trace_id],
              ['Parent span ID', span.parent_span_id],
            ] as const
          )
            .filter(([, id]) => isSet(id))
            .map(([name, id]) => (
              <div key={name} className="contents">
                <dt className="text-muted">{name}</dt>
                <dd className="flex min-w-0 items-center gap-1 font-mono">
                  <span className="truncate">{id}</span>
                  <CopyButton text={id} label={`Copy ${name}`} />
                </dd>
              </div>
            ))}
        </dl>
      </div>
      {span.status_code === 2 && <Banner tone="danger">{span.status_message || 'This span failed.'}</Banner>}
      <Tabs<TabName>
        label="Parts of the span"
        value={shown}
        onChange={setTab}
        tabs={[
          { value: 'attributes', label: 'Attributes', content: <Attributes span={span} timeZone={timeZone} actions={actions} /> },
          ...(query === undefined ? [] : [{ value: 'query' as const, label: 'Query', content: <CodeBlock label="Query" code={query} /> }]),
          { value: 'logs', label: 'Logs', content: <SpanLogs span={span} spans={spans} timeZone={timeZone} /> },
          { value: 'operations', label: 'Operations', content: <TraceOperations span={span} spans={spans} services={services} marked={marked} onMark={onMark} /> },
          { value: 'raw', label: 'Raw', content: <CodeBlock label="Raw span" code={JSON.stringify(span, null, 2)} /> },
        ]}
      />
    </div>
  )
}

function Attributes({ span, timeZone, actions }: { span: Span; timeZone: string; actions: AttributeActions }) {
  return (
    <div className="flex flex-col gap-4">
      {span.events?.map((event, index) => (
        <section key={index}>
          <h4 className="mb-1 font-semibold">
            {event.name} {event.timestamp && <span className="font-normal text-muted">{formatLogTime(event.timestamp, timeZone)}</span>}
          </h4>
          <AttributeList title="Event" values={event.attributes} type="span_attribute" />
        </section>
      ))}
      <AttributeList title="Span attributes" values={span.attributes} type="span_attribute" at={span.timestamp} actions={actions} empty="This span has no attributes." />
      <AttributeList title="Resource attributes" values={span.resource_attributes} type="span_resource_attribute" at={span.timestamp} actions={actions} />
    </div>
  )
}

/** Logs that were written during the trace or the span. */
function SpanLogs({ span, spans, timeZone }: { span: Span; spans: readonly Span[]; timeZone: string }) {
  const teamId = useTeamId()
  const [scope, setScope] = useState<Scope>('trace')
  const own = scope === 'span' ? [span] : spans
  const from = own.reduce((least, { timestamp }) => Math.min(least, Date.parse(timestamp)), Infinity)
  const to = own.reduce((most, { timestamp, duration_nano }) => Math.max(most, Date.parse(timestamp) + duration_nano / 1e6), 0)
  // Clocks of servers differ, and some write a log a little later.
  const dateRange = between(from - 300_000, to + 300_000)
  const id: AttributeFilter =
    scope === 'span'
      ? { key: 'span_id', type: 'log', operator: 'exact', value: [span.span_id] }
      : { key: 'trace_id', type: 'log', operator: 'exact', value: [span.trace_id] }
  const logs = useInfiniteQuery(logsQuery(teamId, { dateRange, filterGroup: [id], orderBy: 'earliest' }))
  const found = logs.data?.pages.flatMap(({ results }) => results) ?? []
  const search = { ...toSearch(dateRange), filters: [id] }
  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <Segmented label="Logs of" options={SCOPES} value={scope} onChange={setScope} />
        <Link to="/project/$teamId/logs" params={{ teamId }} search={search} className="text-accent hover:underline">
          Open in Logs
        </Link>
      </div>
      {logs.error && !logs.data ? (
        <ErrorState error={logs.error} onRetry={() => void logs.refetch()} />
      ) : logs.isPending ? (
        <Skeleton className="h-24" />
      ) : found.length === 0 ? (
        <EmptyState title="No logs">None were written in this {scope}.</EmptyState>
      ) : (
        <ul aria-label="Logs" className="divide-y divide-line rounded-md border border-line font-mono text-xs">
          {found.map((log) => (
            <li key={log.uuid} className="flex items-stretch gap-2 hover:bg-sunken">
              <span className="w-1.5 shrink-0" style={{ background: COLOURS[log.severity_text] ?? COLOURS.trace }}>
                <span className="sr-only">{log.severity_text}</span>
              </span>
              <Link
                to="/project/$teamId/logs"
                params={{ teamId }}
                search={{ ...search, open: log.uuid, at: log.timestamp }}
                className="min-w-0 flex-1 py-1.5 pr-2"
              >
                <span className="text-muted tabular-nums">{formatLogTime(log.timestamp, timeZone).slice(11)}</span>{' '}
                <span className="break-all whitespace-pre-wrap">{log.body || log.event_name}</span>
              </Link>
            </li>
          ))}
        </ul>
      )}
      {logs.hasNextPage && (
        <div>
          <Button size="sm" loading={logs.isFetchingNextPage} onClick={() => void logs.fetchNextPage()}>
            Load more
          </Button>
        </div>
      )}
    </div>
  )
}

const MOST = 50

/** The span and all below it. */
function below(span: Span, spans: readonly Span[]): Span[] {
  const children = new Map<string, Span[]>()
  for (const one of spans) children.set(one.parent_span_id, [...(children.get(one.parent_span_id) ?? []), one])
  const found = new Set<Span>()
  const stack = [span]
  for (let next = stack.pop(); next; next = stack.pop()) {
    if (found.has(next)) continue
    found.add(next)
    stack.push(...(children.get(next.span_id) ?? []))
  }
  return [...found]
}

function TraceOperations({
  span,
  spans,
  services,
  marked,
  onMark,
}: {
  span: Span
  spans: readonly Span[]
  services: readonly string[]
  marked: string | null
  onMark: (operation: string | null) => void
}) {
  const [scope, setScope] = useState<Scope>('trace')
  const all = toOperations(scope === 'span' ? below(span, spans) : spans)
  const total = all.reduce((sum, { self }) => sum + self, 0)
  return (
    <div className="flex flex-col gap-3">
      <Segmented label="Operations of" options={SCOPES} value={scope} onChange={setScope} />
      <table aria-label="Operations of the trace" className="w-full text-xs">
        <thead>
          <tr className="border-b border-line text-left text-muted">
            <th scope="col" className="py-1.5 font-medium">
              Operation
            </th>
            <th scope="col" className="py-1.5 text-right font-medium">
              Spans
            </th>
            <th scope="col" className="py-1.5 text-right font-medium">
              Self time
            </th>
            <th scope="col" className="py-1.5 text-right font-medium">
              Share
            </th>
          </tr>
        </thead>
        <tbody>
          {all.slice(0, MOST).map(({ key, name, service, count, self }) => (
            <tr key={key} className={cx('border-b border-line', key === marked && 'bg-warning-soft')}>
              <td className="py-1.5 pr-2">
                <button
                  type="button"
                  aria-pressed={key === marked}
                  title="Highlight its spans"
                  onClick={() => onMark(key === marked ? null : key)}
                  className="flex items-center gap-1.5 rounded-sm text-left hover:underline"
                >
                  <Dot colour={colourOf(services, service)} />
                  <span className="wrap-anywhere">{name}</span>
                </button>
              </td>
              <td className="py-1.5 text-right tabular-nums">{formatNumber(count)}</td>
              <td className="py-1.5 pl-2 text-right whitespace-nowrap tabular-nums">{formatNanos(self)}</td>
              <td className="py-1.5 pl-2 text-right tabular-nums">{total === 0 ? 0 : ((self / total) * 100).toFixed(1)}%</td>
            </tr>
          ))}
        </tbody>
      </table>
      {all.length > MOST && (
        <p className="text-xs text-muted">
          Showing {MOST} of {formatNumber(all.length)} operations.
        </p>
      )}
    </div>
  )
}
