import { useInfiniteQuery } from '@tanstack/react-query'
import { ChevronsDownUp, ChevronsUpDown, Maximize, Minimize, PanelRightClose, PanelRightOpen, Waypoints } from 'lucide-react'
import { type ReactNode, useEffect, useMemo, useRef, useState } from 'react'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { CopyButton } from '@/components/code-block'
import { Kbd } from '@/components/page'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { PersonName } from '@/features/persons/person-card'
import { RecordingButton } from '@/features/replay/recording-dialog'
import { formatNumber, plural } from '@/lib/format'
import { useShortcut } from '@/lib/shortcuts'
import { useIsPhone } from '@/lib/use-phone'

import { type Span, traceQuery } from './api'
import type { AttributeActions } from './attributes'
import { isBusy, ResizeHandle, Segmented } from './controls'
import { formatNanos, personOf, sessionOf } from './format'
import { SpanInspector } from './span-inspector'
import { isFlag, isNumber, useStored } from './stored'
import { useTimeZone } from './time-zone'
import { type BarRow, BarRows } from './trace-rows'
import { toCalls, toTree, unfolded, visible } from './tree'

const LEAST = 320
const VIEWS = [
  { value: 'waterfall', label: 'Waterfall' },
  { value: 'flame', label: 'Flame graph' },
] as const
const NONE: ReadonlySet<string> = new Set()

/** The spans of a trace with what is said about it as a whole. */
export function useTrace(traceId: string, at: string | null) {
  const query = useInfiniteQuery({ ...traceQuery(useTeamId(), traceId, at), enabled: traceId !== '' })
  const spans = useMemo(() => query.data?.pages.flatMap(({ results }) => results), [query.data])
  const tree = useMemo(() => toTree(spans ?? []), [spans])
  const services = useMemo(() => [...new Set(tree.rows.map(({ span }) => span.service_name))], [tree])
  return { query, spans, tree, services, root: tree.rows[0]?.span }
}
export type Trace = ReturnType<typeof useTrace>

/** Id, length, size and who it was, for the head of the drawer and the page. */
export function TraceFacts({ traceId, trace: { spans, tree, services } }: { traceId: string; trace: Trace }) {
  const failed = spans?.filter(({ status_code }) => status_code === 2).length ?? 0
  // The first span that knows it. Spans of other services often do not.
  const find = (read: (span: Span) => string | null) => {
    for (const span of spans ?? []) {
      const value = read(span)
      if (value !== null) return { value, at: span.timestamp }
    }
    return null
  }
  const person = find((span) => personOf(span))
  const session = find((span) => sessionOf(span))
  return (
    <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted">
      <span className="flex min-w-0 items-center gap-1 font-mono">
        <span className="truncate">{traceId}</span>
        <CopyButton text={traceId} label="Copy trace ID" />
      </span>
      {spans && spans.length > 0 && (
        <>
          <Badge>{formatNanos(Math.round(tree.duration * 1e6))}</Badge>
          <Badge>{`${plural(spans.length, 'span')} · ${plural(services.length, 'service')}`}</Badge>
          {failed > 0 && <Badge tone="danger">{`${plural(failed, 'error')}`}</Badge>}
          {person && <PersonName person={{ distinctId: person.value }} />}
          {session && <RecordingButton sessionId={session.value} at={session.at} label="Recording" />}
        </>
      )}
    </div>
  )
}

/** The spans of a trace at the left, and one of them at the right. */
export function TraceView({
  trace,
  selected,
  onSelect,
  actions,
  isFull,
  onFull,
}: {
  trace: Trace
  selected: string | undefined
  onSelect: (span: Span) => void
  actions: AttributeActions
  isFull?: boolean
  onFull?: (isFull: boolean) => void
}) {
  const { query, spans, tree, services, root } = trace
  const isPhone = useIsPhone()
  const [timeZone] = useTimeZone()
  const [view, setView] = useState<(typeof VIEWS)[number]['value']>('waterfall')
  const [closed, setClosed] = useState(NONE)
  const [operation, setOperation] = useState<string | null>(null)
  const [hasInspector, setInspector] = useStored('inspector', true, isFlag)
  const [share, setShare] = useStored('inspector-share', 0.4, isNumber)
  const area = useRef<HTMLDivElement>(null)
  const calls = useMemo(() => toCalls(tree.rows), [tree])

  const open = spans?.find(({ span_id }) => span_id === selected?.toUpperCase()) ?? root
  const isMarked = (span: Span) => `${span.service_name}\n${span.name}` === operation
  const isWaterfall = view === 'waterfall'
  const whole = tree.duration * 1e6 || 1
  const longest = Math.max(1, ...calls.filter(({ depth }) => depth === 0).map(({ total }) => total))
  const rows: (BarRow & { span: Span })[] = isWaterfall
    ? visible(tree.rows, closed).map(({ span, depth, below, start }) => ({
        key: span.uuid,
        name: span.name,
        service: span.service_name,
        depth,
        below,
        isFailed: span.status_code === 2,
        from: (start * 1e6) / whole,
        width: span.duration_nano / whole,
        text: formatNanos(span.duration_nano),
        span,
      }))
    : unfolded(calls, ({ key }) => key, closed).map((call) => ({
        key: call.key,
        name: call.count > 1 ? `${call.name} ×${formatNumber(call.count)}` : call.name,
        service: call.service,
        depth: call.depth,
        below: call.below,
        isFailed: call.errors > 0,
        from: 0,
        width: Math.min(1, call.total / longest),
        text: `${formatNanos(call.total)} · self ${formatNanos(call.self)}`,
        span: call.spans[0]!,
      }))
  const current = isWaterfall ? rows.find(({ span }) => span === open) : rows.find(({ key }) => calls.some((call) => call.key === key && open && call.spans.includes(open)))
  const marked = new Set(operation === null ? [] : rows.filter(({ span }) => isMarked(span)).map(({ key }) => key))
  const toggle = (key: string) => {
    const next = new Set(closed)
    if (!next.delete(key)) next.add(key)
    setClosed(next)
  }
  const foldAll = () => {
    // The first row stays open, or there would be nothing left to see.
    const all = isWaterfall
      ? tree.rows.filter(({ below, depth }) => below > 0 && depth > 0).map(({ span }) => span.uuid)
      : calls.filter(({ below, depth }) => below > 0 && depth > 0).map(({ key }) => key)
    setClosed(new Set(all))
  }

  const move = (by: number) => {
    const at = rows.findIndex(({ key }) => key === current?.key)
    const next = rows[Math.min(rows.length - 1, Math.max(0, at + by))]
    if (next) onSelect(next.span)
  }
  const keys = { enabled: rows.length > 0, group: 'Trace' }
  useShortcut('j', 'Next span', () => move(1), keys)
  useShortcut('k', 'Previous span', () => move(-1), keys)
  const onArrow = useRef<(event: KeyboardEvent) => void>(undefined)
  useEffect(() => {
    onArrow.current = (event) => {
      if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey || isBusy(event.target)) return
      if (event.target instanceof Element && event.target.closest('[role=separator], [role=tablist], [role=slider]')) return
      const isLeft = event.key === 'ArrowLeft'
      if ((!isLeft && event.key !== 'ArrowRight') || !current || current.below === 0 || closed.has(current.key) === isLeft) return
      event.preventDefault()
      toggle(current.key)
    }
  })
  useEffect(() => {
    const listen = (event: KeyboardEvent) => onArrow.current?.(event)
    window.addEventListener('keydown', listen)
    return () => window.removeEventListener('keydown', listen)
  }, [])

  if (query.error && !spans) return <ErrorState error={query.error} onRetry={() => void query.refetch()} />
  if (!spans) return <LoadingState />
  if (!open) {
    return (
      <EmptyState icon={<Waypoints size={20} aria-hidden />} title="This trace is not here">
        It has expired, or none of its spans has arrived yet.
      </EmptyState>
    )
  }
  const width = area.current?.clientWidth ?? 1000
  const size = Math.min(width / 2, Math.max(LEAST, share * width))
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3">
      {query.hasNextPage && (
        <Banner tone="warning">
          This trace has more than {formatNumber(spans.length)} spans.{' '}
          <Button size="sm" loading={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>
            Load more
          </Button>
        </Banner>
      )}
      {root && !root.is_root_span && (
        <Banner>The first span of this trace is missing: it has not arrived, it was not sent, or a drop rule left it out.</Banner>
      )}
      <div ref={area} className="flex min-h-0 flex-1 flex-col gap-1 md:flex-row">
        <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <Segmented
              label="Show the trace as"
              options={VIEWS}
              value={view}
              onChange={(next) => {
                setView(next)
                setClosed(NONE)
              }}
            />
            <IconButton size="sm" label="Fold all" icon={<ChevronsDownUp size={14} aria-hidden />} onClick={foldAll} />
            <IconButton size="sm" label="Unfold all" icon={<ChevronsUpDown size={14} aria-hidden />} onClick={() => setClosed(NONE)} />
          </div>
          <BarRows
            label={isWaterfall ? 'Spans' : 'Calls'}
            rows={rows}
            services={services}
            closed={closed}
            onToggle={toggle}
            selected={current?.key ?? null}
            marked={marked}
            onSelect={(key) => {
              const row = rows.find((one) => one.key === key)
              if (!row) return
              setInspector(true)
              onSelect(row.span)
            }}
            tick={(part) => formatNanos(Math.round(part * (isWaterfall ? whole : longest)))}
          />
        </div>
        {hasInspector && (
          <>
            {!isPhone && (
              <ResizeHandle
                label="Width of the span"
                side="right"
                size={size}
                min={LEAST}
                max={width / 2}
                onChange={(next) => setShare(Math.min(width / 2, Math.max(LEAST, next)) / width)}
              />
            )}
            <section aria-label="Span" className="min-h-0 shrink-0 overflow-y-auto max-md:pt-3 md:pl-2" style={isPhone ? undefined : { width: size, maxWidth: '50%' }}>
              <SpanInspector
                span={open}
                spans={spans}
                services={services}
                timeZone={timeZone}
                actions={actions}
                marked={operation}
                onMark={setOperation}
              />
            </section>
          </>
        )}
      </div>
      <div className="flex shrink-0 flex-wrap items-center gap-x-4 gap-y-1 border-t border-line pt-2 text-xs text-muted">
        {!isPhone && (
          <>
            {onFull && <Key names={['Esc']}>Close</Key>}
            <Key names={['j', 'k']}>Next and previous span</Key>
            <Key names={['←', '→']}>Fold and unfold</Key>
          </>
        )}
        <span className="ml-auto flex gap-1">
          <IconButton
            size="sm"
            label={hasInspector ? 'Hide the span' : 'Show the span'}
            aria-expanded={hasInspector}
            icon={hasInspector ? <PanelRightClose size={14} aria-hidden /> : <PanelRightOpen size={14} aria-hidden />}
            onClick={() => setInspector(!hasInspector)}
          />
          {onFull && !isPhone && (
            <IconButton
              size="sm"
              label={isFull ? 'Leave full screen' : 'Full screen'}
              icon={isFull ? <Minimize size={14} aria-hidden /> : <Maximize size={14} aria-hidden />}
              onClick={() => onFull(!isFull)}
            />
          )}
        </span>
      </div>
    </div>
  )
}

function Key({ names, children }: { names: string[]; children: ReactNode }) {
  return (
    <span className="flex items-center gap-1">
      {names.map((name) => (
        <Kbd key={name}>{name}</Kbd>
      ))}
      {children}
    </span>
  )
}
