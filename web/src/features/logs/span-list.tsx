import { useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowUp, Copy, Link2 } from 'lucide-react'
import { type MouseEvent, type ReactNode, useEffect, useRef } from 'react'

import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { cx } from '@/lib/cx'
import { formatNumber, plural } from '@/lib/format'

import { copy } from './actions'
import type { Span } from './api'
import type { LogColumn } from './columns'
import { ResizeHandle } from './controls'
import { formatLogTime, formatNanos } from './format'
import { attributeOf, isOrphan, kindOf, spanLabel, spanWidth } from './span-columns'

const ROW_HEIGHT = 36
const ACTIONS = 150

/** Rows of spans, or of traces by their first span. Only what is in sight is in the page. */
export function SpanList({
  label,
  spans,
  columns,
  onColumns,
  timeZone,
  sort,
  onSort,
  open,
  onOpen,
  linkOf,
  onEnd,
  onVisible,
  end,
  className,
}: {
  label: string
  spans: readonly Span[]
  columns: LogColumn[]
  onColumns: (columns: LogColumn[]) => void
  timeZone: string
  sort: { by: 'timestamp' | 'duration'; isAscending: boolean }
  onSort: (by: 'timestamp' | 'duration') => void
  /** Trace and span that are open. */
  open: { trace: string; span: string | undefined } | null
  onOpen: (span: Span) => void
  linkOf: (span: Span) => string
  onEnd: () => void
  onVisible: (times: { from: number; to: number } | null) => void
  end?: ReactNode
  className?: string
}) {
  const scroller = useRef<HTMLDivElement>(null)
  const virtual = useVirtualizer({
    count: spans.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
    getItemKey: (index) => spans[index]?.uuid ?? index,
    initialRect: { width: 1000, height: 600 },
  })
  const endIndex = virtual.range?.endIndex ?? -1
  const isNearEnd = spans.length > 0 && endIndex >= spans.length - 20
  useEffect(() => {
    if (isNearEnd) onEnd()
  }, [isNearEnd, spans.length, onEnd])
  // In the order of the time only: else the rows in sight are from everywhere.
  const first = sort.by === 'timestamp' ? spans[virtual.range?.startIndex ?? 0] : undefined
  const last = spans[Math.min(endIndex, spans.length - 1)]
  const times = first && last ? [Date.parse(first.timestamp), Date.parse(last.timestamp)] : null
  const from = times && Math.min(...times)
  const to = times && Math.max(...times)
  useEffect(() => {
    onVisible(from === null || to === null ? null : { from, to })
  }, [from, to, onVisible])

  const template = `${columns.map((column) => `${spanWidth(column)}px`).join(' ')} minmax(${ACTIONS}px, 1fr)`
  const least = ACTIONS + columns.reduce((sum, column) => sum + spanWidth(column), 0)
  return (
    <div ref={scroller} tabIndex={-1} className={cx('min-h-0 overflow-auto outline-none', className)}>
      <div role="table" aria-label={label} aria-rowcount={spans.length + 1} style={{ minWidth: least }}>
        <div role="rowgroup" className="sticky top-0 z-10">
          <div role="row" className="grid h-8 items-center border-b border-line bg-surface text-xs font-medium text-muted" style={{ gridTemplateColumns: template }}>
            {columns.map((column) => {
              const by = column.id === 'timestamp' || column.id === 'duration' ? column.id : null
              const isSorted = by !== null && sort.by === by
              const Arrow = sort.isAscending ? ArrowUp : ArrowDown
              const name = spanLabel(column)
              return (
                <span
                  key={column.id}
                  role="columnheader"
                  {...(by !== null && { 'aria-sort': isSorted ? (sort.isAscending ? ('ascending' as const) : ('descending' as const)) : ('none' as const) })}
                  className="flex h-full min-w-0 items-center pl-3"
                >
                  {by === null ? (
                    <span className="truncate" title={name}>
                      {name}
                    </span>
                  ) : (
                    <button type="button" onClick={() => onSort(by)} className={cx('flex items-center gap-1 rounded-sm hover:text-text', isSorted && 'text-text')}>
                      {name}
                      {isSorted && <Arrow size={12} aria-hidden />}
                    </button>
                  )}
                  <ResizeHandle
                    label={`Width of ${name}`}
                    side="left"
                    size={spanWidth(column)}
                    min={80}
                    max={2000}
                    onChange={(width) =>
                      onColumns(columns.map((one) => (one.id === column.id ? { ...one, width: Math.round(Math.min(2000, Math.max(80, width))) } : one)))
                    }
                    className="ml-auto h-full"
                  />
                </span>
              )
            })}
            <span role="columnheader" className="px-3">
              <span className="sr-only">Actions</span>
            </span>
          </div>
        </div>
        <div role="rowgroup" className="relative" style={{ height: virtual.getTotalSize() }}>
          {virtual.getVirtualItems().map(({ index, start, key }) => {
            const span = spans[index]!
            const isOpen = open?.trace === span.trace_id && (open.span === undefined || open.span === span.span_id)
            const onClick = (event: MouseEvent) => {
              if ((event.target as Element).closest('a, button') || window.getSelection()?.toString()) return
              onOpen(span)
            }
            return (
              // The buttons in it do the same for the keyboard.
              <div
                key={key}
                role="row"
                aria-rowindex={index + 2}
                onClick={onClick}
                className={cx(
                  'absolute inset-x-0 top-0 grid cursor-pointer items-center border-b border-line hover:bg-sunken',
                  isOpen && 'bg-accent-soft ring-1 ring-accent ring-inset',
                )}
                style={{ gridTemplateColumns: template, height: ROW_HEIGHT, transform: `translateY(${start}px)` }}
              >
                {columns.map(({ id }) => (
                  <span key={id} role="cell" className="min-w-0 truncate px-3">
                    <Cell span={span} id={id} timeZone={timeZone} />
                  </span>
                ))}
                <span role="cell" className="flex items-center px-3">
                  <Button size="sm" aria-label={`View trace of ${span.name}`} onClick={() => onOpen(span)}>
                    View trace
                  </Button>
                  <IconButton size="sm" label="Copy trace ID" icon={<Copy size={14} aria-hidden />} onClick={() => copy(span.trace_id, 'trace ID')} />
                  <IconButton size="sm" label="Copy link to trace" icon={<Link2 size={14} aria-hidden />} onClick={() => copy(linkOf(span), 'link')} />
                </span>
              </div>
            )
          })}
        </div>
      </div>
      {end}
    </div>
  )
}

export function StatusBadge({ span }: { span: Pick<Span, 'status_code'> }) {
  return span.status_code === 2 ? <Badge tone="danger">Error</Badge> : <Badge>{span.status_code === 1 ? 'OK' : 'Unset'}</Badge>
}

function Cell({ span, id, timeZone }: { span: Span; id: string; timeZone: string }) {
  switch (id) {
    case 'timestamp':
      return <span className="font-mono text-xs tabular-nums">{formatLogTime(span.timestamp, timeZone)}</span>
    case 'name':
      return (
        <span className="flex min-w-0 items-center gap-1.5">
          <span className="truncate font-medium" title={span.name}>
            {span.name}
          </span>
          {span.is_root_span && <Badge>trace</Badge>}
          {isOrphan(span) && <Badge tone="warning">orphan</Badge>}
          {span.trace_span_count !== undefined && <span className="shrink-0 text-xs text-muted">{plural(span.trace_span_count, 'span')}</span>}
          {!!span.trace_error_count && <Badge tone="danger">{`${formatNumber(span.trace_error_count)} failed`}</Badge>}
        </span>
      )
    case 'service':
      return <span title={span.service_name}>{span.service_name}</span>
    case 'kind':
      return kindOf(span)
    case 'duration':
      return <span className="tabular-nums">{formatNanos(span.trace_span_count === undefined ? span.duration_nano : Math.max(span.duration_nano, span.trace_duration))}</span>
    case 'status':
      return <StatusBadge span={span} />
    case 'trace_id':
      return (
        <span className="font-mono text-xs" title={span.trace_id}>
          {span.trace_id}
        </span>
      )
  }
  const value = attributeOf(span, id)
  return value === '' ? <span className="text-muted">–</span> : <span title={value}>{value}</span>
}
