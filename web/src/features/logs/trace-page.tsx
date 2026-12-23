import { useInfiniteQuery, useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { useVirtualizer } from '@tanstack/react-virtual'
import { ChevronDown, ChevronRight, Waypoints } from 'lucide-react'
import { useMemo, useRef, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton, LinkButton } from '@/components/button'
import { PageHeader } from '@/components/page'
import { SidePanel } from '@/components/side-panel'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { cx } from '@/lib/cx'
import { formatNumber, plural } from '@/lib/format'

import { logsQuery, settingsQuery, type Span, traceQuery } from './api'
import { AttributeList, Row, Rows, SessionLinks } from './attributes'
import { formatLogTime, formatNanos, personOf, sessionOf } from './format'
import { PersonLink } from './person-link'
import { toTree, visible } from './tree'

const route = getRouteApi('/signed-in/project/$teamId/traces/$traceId')
const KINDS = ['Unspecified', 'Internal', 'Server', 'Client', 'Producer', 'Consumer']
const ROW_HEIGHT = 32

export function TracePage() {
  const { team } = useCurrentProject()
  const { traceId } = route.useParams()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const trace = useInfiniteQuery(traceQuery(team.id, traceId))
  const spans = useMemo(() => trace.data?.pages.flatMap(({ results }) => results), [trace.data])
  const tree = useMemo(() => toTree(spans ?? []), [spans])
  const [closed, setClosed] = useState<ReadonlySet<string>>(new Set())
  const rows = useMemo(() => visible(tree.rows, closed), [tree, closed])
  const root = tree.rows[0]?.span
  const open = spans?.find(({ span_id }) => span_id === search.span?.toUpperCase())
  const select = (span: string | undefined) => void navigate({ search: { span }, replace: true })
  const failed = spans?.filter(({ status_code }) => status_code === 2).length ?? 0
  const toggle = (id: string) => {
    const next = new Set(closed)
    if (!next.delete(id)) next.add(id)
    setClosed(next)
  }
  return (
    <>
      <PageHeader
        title={root?.name ?? 'Trace'}
        back={
          <Link to="/project/$teamId/traces" params={{ teamId: team.id }} className="text-accent hover:underline">
            Traces
          </Link>
        }
        {...(root && {
          description: `${formatLogTime(root.timestamp, team.timezone)} · ${formatNanos(tree.duration * 1e6)} · ${plural(spans?.length ?? 0, 'span')}`,
        })}
        actions={failed > 0 && <Badge tone="danger">{`${formatNumber(failed)} failed`}</Badge>}
      />
      {trace.error && !spans ? (
        <ErrorState error={trace.error} onRetry={() => void trace.refetch()} />
      ) : !spans ? (
        <LoadingState />
      ) : spans.length === 0 ? (
        <EmptyState
          icon={<Waypoints size={20} aria-hidden />}
          title="This trace is not here"
          action={
            <LinkButton to="/project/$teamId/traces" params={{ teamId: team.id }}>
              All traces
            </LinkButton>
          }
        >
          It has expired, or none of its spans has arrived yet.
        </EmptyState>
      ) : (
        <>
          {trace.hasNextPage && (
            <div className="mb-3">
              <Banner tone="warning">
                This trace has more than {formatNumber(spans.length)} spans.{' '}
                <Button size="sm" loading={trace.isFetchingNextPage} onClick={() => void trace.fetchNextPage()}>
                  Load more
                </Button>
              </Banner>
            </div>
          )}
          <Waterfall
            rows={rows}
            duration={tree.duration}
            closed={closed}
            onToggle={toggle}
            selected={open?.span_id}
            onSelect={select}
          />
        </>
      )}
      <SidePanel
        open={open !== undefined}
        onClose={() => select(undefined)}
        title={open?.name ?? ''}
        contentKey={open?.uuid ?? ''}
        size="lg"
      >
        {open && <Details span={open} />}
      </SidePanel>
    </>
  )
}

function Waterfall({
  rows,
  duration,
  closed,
  onToggle,
  selected,
  onSelect,
}: {
  rows: ReturnType<typeof visible>
  duration: number
  closed: ReadonlySet<string>
  onToggle: (id: string) => void
  selected: string | undefined
  onSelect: (span: string | undefined) => void
}) {
  const scroller = useRef<HTMLDivElement>(null)
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 20,
    initialRect: { width: 1000, height: 600 },
  })
  const share = (milliseconds: number) => (duration > 0 ? (milliseconds / duration) * 100 : 0)
  return (
    <div ref={scroller} className="max-h-[calc(100dvh-12rem)] overflow-y-auto rounded-lg border border-line bg-surface">
      <ul aria-label="Spans" className="relative" style={{ height: virtual.getTotalSize() }}>
        {virtual.getVirtualItems().map(({ index, start }) => {
          const { span, depth, below, start: after } = rows[index]!
          const isFailed = span.status_code === 2
          const isClosed = closed.has(span.uuid)
          const width = Math.max(share(span.duration_nano / 1e6), 0.3)
          return (
            <li
              key={span.uuid}
              className={cx(
                'absolute inset-x-0 grid grid-cols-[minmax(0,2fr)_minmax(0,3fr)] items-center gap-2 border-b border-line px-2',
                span.span_id === selected && 'bg-accent-soft',
              )}
              style={{ top: start, height: ROW_HEIGHT }}
            >
              <span className="flex min-w-0 items-center gap-1" style={{ paddingLeft: `${Math.min(depth, 20) * 0.75}rem` }}>
                {below > 0 ? (
                  <IconButton
                    size="sm"
                    label={`${isClosed ? 'Show' : 'Hide'} ${plural(below, 'span')} below ${span.name}`}
                    aria-expanded={!isClosed}
                    icon={isClosed ? <ChevronRight size={14} aria-hidden /> : <ChevronDown size={14} aria-hidden />}
                    onClick={() => onToggle(span.uuid)}
                  />
                ) : (
                  <span className="w-6 shrink-0" />
                )}
                <button
                  type="button"
                  aria-pressed={span.span_id === selected}
                  onClick={() => onSelect(span.span_id === selected ? undefined : span.span_id)}
                  className="min-w-0 truncate rounded-sm text-left hover:underline"
                >
                  <span className={cx('font-medium', isFailed && 'text-danger')}>{span.name}</span>{' '}
                  <span className="text-muted">
                    {span.service_name}
                    {isFailed && ' · failed'}
                  </span>
                </button>
              </span>
              <span className="relative flex h-full items-center">
                <span
                  aria-hidden
                  className={cx('absolute h-3 rounded-sm', isFailed ? 'bg-danger' : 'bg-accent')}
                  style={{ left: `${Math.min(share(after), 99.7)}%`, width: `${width}%`, maxWidth: '100%' }}
                />
                <span className="relative ml-auto rounded-sm bg-surface px-1 text-xs tabular-nums">
                  {formatNanos(span.duration_nano)}
                </span>
              </span>
            </li>
          )
        })}
      </ul>
    </div>
  )
}

function Details({ span }: { span: Span }) {
  const { team } = useCurrentProject()
  const settings = useQuery(settingsQuery(team.id))
  const session = sessionOf(span, settings.data?.session_id_attribute_keys)
  const person = personOf(span, settings.data?.distinct_id_attribute_keys)
  return (
    <div className="flex flex-col gap-4">
      {span.status_code === 2 && <Banner tone="danger">{span.status_message || 'This span failed.'}</Banner>}
      <Rows>
        <Row name="Service">{span.service_name || '–'}</Row>
        <Row name="Kind">{KINDS[span.kind] ?? span.kind}</Row>
        <Row name="Start">{formatLogTime(span.timestamp, team.timezone)}</Row>
        <Row name="Duration">{formatNanos(span.duration_nano)}</Row>
        {span.self_time_nano !== undefined && <Row name="Without its children">{formatNanos(span.self_time_nano)}</Row>}
        <Row name="Span">{span.span_id}</Row>
        {session && (
          <Row name="Session">
            <SessionLinks teamId={team.id} session={session} />
          </Row>
        )}
        {person && (
          <Row name="Person">
            <PersonLink teamId={team.id} distinctId={person} />
          </Row>
        )}
      </Rows>
      {span.events?.map((event, index) => (
        <section key={index}>
          <h3 className="mb-1 font-semibold">
            {event.name}{' '}
            {event.timestamp && (
              <span className="font-normal text-muted">{formatLogTime(event.timestamp, team.timezone)}</span>
            )}
          </h3>
          <AttributeList title="Details" values={event.attributes} type="span_attribute" />
        </section>
      ))}
      <AttributeList title="Attributes" values={span.attributes} type="span_attribute" />
      <AttributeList title="Resource" values={span.resource_attributes} type="span_resource_attribute" />
      <SpanLogs span={span} />
    </div>
  )
}

/** Logs that were written during the span. */
function SpanLogs({ span }: { span: Span }) {
  const { team } = useCurrentProject()
  const filter = {
    dateRange: {
      date_from: new Date(Date.parse(span.timestamp) - 3_600_000).toISOString(),
      date_to: new Date(Date.parse(span.end_time) + 3_600_000).toISOString(),
    },
    filterGroup: [{ key: 'span_id', type: 'log' as const, operator: 'exact', value: [span.span_id] }],
  }
  const logs = useInfiniteQuery(logsQuery(team.id, filter))
  const found = logs.data?.pages.flatMap(({ results }) => results) ?? []
  return (
    <section>
      <h3 className="mb-1 font-semibold">Logs</h3>
      {logs.error ? (
        <ErrorState error={logs.error} />
      ) : found.length === 0 ? (
        <p className="text-muted">{logs.isPending ? 'Loading…' : 'None were written in this span.'}</p>
      ) : (
        <Rows>
          {found.map((log) => (
            <Row key={log.uuid} name={formatLogTime(log.timestamp, team.timezone)}>
              {log.body}
            </Row>
          ))}
        </Rows>
      )}
    </section>
  )
}
