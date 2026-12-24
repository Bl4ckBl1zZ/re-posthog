import { useVirtualizer } from '@tanstack/react-virtual'
import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, ChevronRight, EllipsisVertical, X } from 'lucide-react'
import { type MouseEvent, type ReactNode, type Ref, useEffect, useImperativeHandle, useRef, useState } from 'react'

import { IconButton } from '@/components/button'
import { Menu, MenuItem, MenuSeparator } from '@/components/menu'
import { PickBox } from '@/components/switch'
import { PersonName } from '@/features/persons/person-card'
import { cx } from '@/lib/cx'

import { type LogContext, pretty, useIdentity } from './actions'
import type { Log } from './api'
import { labelOf, type LogColumn, MAX_WIDTH, MIN_WIDTH, moved, valueOf, widthOf } from './columns'
import { ResizeHandle } from './controls'
import { formatLogTime } from './format'
import { RowActions } from './row-actions'
import { COLOURS } from './volume-chart'

/** Of the coloured line, the box to select and the arrow. */
const CONTROLS = 64
const MESSAGE = 300
const ROW_HEIGHT = 32

export interface LogListHandle {
  scrollTo: (index: number) => void
  /** Moves the text of a row that does not wrap: -1 is to the left. */
  scrollRow: (uuid: string, by: number) => void
}

interface LogListProps {
  label: string
  logs: readonly Log[]
  columns: LogColumn[]
  onColumns: (columns: LogColumn[]) => void
  timeZone: string
  isWrapped: boolean
  isEarliestFirst: boolean
  onOrder?: () => void
  /** The row that the keys are at. */
  cursor: string | null
  open: string | null
  onOpen: (log: Log) => void
  selected: ReadonlySet<string>
  onSelected: (selected: ReadonlySet<string>) => void
  pinned: ReadonlySet<string>
  onPin: (log: Log) => void
  prettified: ReadonlySet<string>
  onPretty: (uuid: string) => void
  fresh?: ReadonlySet<string>
  onContext: (context: LogContext) => void
  /** Rows of the pinned list look like others, and those in the list below are paler. */
  isPinnedList?: boolean
  onVisible?: (times: { from: number; to: number } | null) => void
  onEnd?: () => void
  /** Below the last row: more is loading, or loading has failed. */
  end?: ReactNode
  className?: string
  ref?: Ref<LogListHandle>
}

const toggled = (set: ReadonlySet<string>, ids: readonly string[], on: boolean) => {
  const next = new Set(set)
  for (const id of ids) {
    if (on) next.add(id)
    else next.delete(id)
  }
  return next
}

/** Rows of logs. Only what is in sight is in the page, and each row is as high as its text. */
export function LogList({
  label,
  logs,
  columns,
  onColumns,
  timeZone,
  isWrapped,
  isEarliestFirst,
  onOrder,
  cursor,
  open,
  onOpen,
  selected,
  onSelected,
  pinned,
  onPin,
  prettified,
  onPretty,
  fresh,
  onContext,
  isPinnedList = false,
  onVisible,
  onEnd,
  end,
  className,
  ref,
}: LogListProps) {
  const scroller = useRef<HTMLDivElement>(null)
  const last = useRef<number | null>(null)
  const virtual = useVirtualizer({
    count: logs.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 10,
    getItemKey: (index) => logs[index]?.uuid ?? index,
    initialRect: { width: 1000, height: 600 },
  })
  useImperativeHandle(ref, () => ({
    scrollTo: (index) => virtual.scrollToIndex(index, { align: 'auto' }),
    scrollRow: (uuid, by) => scroller.current?.querySelector(`[data-message="${CSS.escape(uuid)}"]`)?.scrollBy({ left: by * 240 }),
  }))

  const startIndex = virtual.range?.startIndex ?? 0
  const endIndex = virtual.range?.endIndex ?? -1
  const first = logs[startIndex]
  const final = logs[Math.min(endIndex, logs.length - 1)]
  const times = first && final ? [Date.parse(first.timestamp), Date.parse(final.timestamp)] : null
  const from = times && Math.min(...times)
  const to = times && Math.max(...times)
  useEffect(() => {
    onVisible?.(from === null || to === null ? null : { from, to })
  }, [from, to, onVisible])

  const isNearEnd = logs.length > 0 && endIndex >= logs.length - 20
  useEffect(() => {
    if (isNearEnd) onEnd?.()
  }, [isNearEnd, logs.length, onEnd])

  const template = `${CONTROLS}px ${columns.map((column) => `${widthOf(column)}px`).join(' ')} minmax(${MESSAGE}px, 1fr)`
  const least = CONTROLS + MESSAGE + columns.reduce((sum, column) => sum + widthOf(column), 0)
  const ids = logs.map(({ uuid }) => uuid)
  const allSelected = ids.length > 0 && ids.every((id) => selected.has(id))
  const select = (index: number, on: boolean, isRange: boolean) => {
    const start = isRange && last.current !== null ? last.current : index
    onSelected(toggled(selected, ids.slice(Math.min(start, index), Math.max(start, index) + 1), on))
    last.current = index
  }
  return (
    <div ref={scroller} tabIndex={-1} className={cx('min-h-0 overflow-auto outline-none', className)}>
      <div role="table" aria-label={label} aria-rowcount={logs.length + 1} style={{ minWidth: least }}>
        <div role="rowgroup" className={cx('sticky top-0 z-10', isPinnedList && 'hidden')}>
          <div role="row" className="grid h-8 items-center border-b border-line bg-surface text-xs font-medium text-muted" style={{ gridTemplateColumns: template }}>
            <span role="columnheader" className="flex items-center pl-3">
              <PickBox label="Select all loaded logs" checked={allSelected} onChange={(on) => onSelected(toggled(selected, ids, on))} />
            </span>
            {columns.map((column, index) => (
              <Header
                key={column.id}
                column={column}
                index={index}
                columns={columns}
                onColumns={onColumns}
                order={column.id === 'timestamp' && onOrder ? { isEarliestFirst, onOrder } : null}
              />
            ))}
            <span role="columnheader" className="px-2">
              Message
            </span>
          </div>
        </div>
        <div role="rowgroup" className="relative" style={{ height: virtual.getTotalSize() }}>
          {virtual.getVirtualItems().map(({ index, start, key }) => {
            const log = logs[index]!
            return (
              <Row
                key={key}
                log={log}
                index={index}
                start={start}
                measure={virtual.measureElement}
                template={template}
                columns={columns}
                timeZone={timeZone}
                isWrapped={isWrapped}
                isCursor={cursor === log.uuid || open === log.uuid}
                isOpen={open === log.uuid}
                isSelected={selected.has(log.uuid)}
                isPinned={pinned.has(log.uuid)}
                isPale={!isPinnedList && pinned.has(log.uuid)}
                isPretty={prettified.has(log.uuid)}
                isFresh={fresh?.has(log.uuid) ?? false}
                onOpen={() => onOpen(log)}
                onSelect={(on, isRange) => select(index, on, isRange)}
                onPin={() => onPin(log)}
                onPretty={() => onPretty(log.uuid)}
                onContext={onContext}
              />
            )
          })}
        </div>
      </div>
      {end}
    </div>
  )
}

function Header({
  column,
  index,
  columns,
  onColumns,
  order,
}: {
  column: LogColumn
  index: number
  columns: LogColumn[]
  onColumns: (columns: LogColumn[]) => void
  order: { isEarliestFirst: boolean; onOrder: () => void } | null
}) {
  const label = labelOf(column)
  const Arrow = order?.isEarliestFirst ? ArrowUp : ArrowDown
  const resize = (width: number) =>
    onColumns(columns.map((one) => (one.id === column.id ? { ...one, width: Math.round(Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width))) } : one)))
  return (
    <span
      role="columnheader"
      {...(order && { 'aria-sort': order.isEarliestFirst ? ('ascending' as const) : ('descending' as const) })}
      className="group flex h-full min-w-0 items-center pl-2"
    >
      {order ? (
        <button type="button" onClick={order.onOrder} className="flex min-w-0 items-center gap-1 rounded-sm hover:text-text">
          <span className="truncate">{label}</span>
          <Arrow size={12} aria-hidden />
        </button>
      ) : (
        <span className="truncate" title={label}>
          {label}
        </span>
      )}
      <span className="ml-auto opacity-0 group-focus-within:opacity-100 group-hover:opacity-100 pointer-coarse:opacity-100">
        <Menu align="end" trigger={<IconButton size="sm" label={`Column ${label}`} icon={<EllipsisVertical size={12} aria-hidden />} />}>
          <MenuItem icon={<ArrowLeft size={14} aria-hidden />} disabled={index === 0} onSelect={() => onColumns(moved(columns, index, -1))}>
            Move left
          </MenuItem>
          <MenuItem
            icon={<ArrowRight size={14} aria-hidden />}
            disabled={index === columns.length - 1}
            onSelect={() => onColumns(moved(columns, index, 1))}
          >
            Move right
          </MenuItem>
          <MenuSeparator />
          <MenuItem icon={<X size={14} aria-hidden />} danger onSelect={() => onColumns(columns.filter(({ id }) => id !== column.id))}>
            Remove column
          </MenuItem>
        </Menu>
      </span>
      <ResizeHandle label={`Width of ${label}`} side="left" size={widthOf(column)} min={MIN_WIDTH} max={MAX_WIDTH} onChange={resize} className="h-full" />
    </span>
  )
}

interface RowProps {
  log: Log
  index: number
  start: number
  measure: (element: HTMLElement | null) => void
  template: string
  columns: LogColumn[]
  timeZone: string
  isWrapped: boolean
  isCursor: boolean
  isOpen: boolean
  isSelected: boolean
  isPinned: boolean
  isPale: boolean
  isPretty: boolean
  isFresh: boolean
  onOpen: () => void
  onSelect: (on: boolean, isRange: boolean) => void
  onPin: () => void
  onPretty: () => void
  onContext: (context: LogContext) => void
}

function Row(props: RowProps) {
  const { log, index, start, measure, template, columns, timeZone, isWrapped, isCursor, isOpen, isSelected, isPale, isPretty, isFresh } = props
  const [isNear, setNear] = useState(false)
  const message = useRef<HTMLSpanElement>(null)
  const isRange = useRef(false)
  const onClick = (event: MouseEvent) => {
    if ((event.target as Element).closest('a, button, [role=checkbox], [role=menu], [role=dialog]')) return
    if (event.shiftKey) {
      window.getSelection()?.removeAllRanges()
      props.onSelect(true, true)
      return
    }
    // Somebody who has marked a part of the text wants to copy it.
    if (window.getSelection()?.toString()) return
    props.onOpen()
  }
  const json = isPretty ? pretty(log.body) : null
  const text = json ?? (log.body || log.event_name)
  return (
    // The button in it does the same for the keyboard.
    <div
      ref={measure}
      role="row"
      aria-rowindex={index + 2}
      data-index={index}
      onClick={onClick}
      onPointerEnter={() => setNear(true)}
      onPointerLeave={() => setNear(false)}
      onFocus={() => setNear(true)}
      onBlur={(event) => !event.currentTarget.contains(event.relatedTarget) && setNear(false)}
      className={cx(
        'absolute inset-x-0 top-0 grid min-h-8 cursor-pointer items-start border-b border-line font-mono text-xs hover:bg-sunken',
        isFresh && 'bg-success-soft',
        isSelected && 'bg-accent-soft',
        isCursor && 'bg-accent-soft ring-1 ring-accent ring-inset',
        isPale && 'text-muted',
      )}
      style={{ gridTemplateColumns: template, transform: `translateY(${start}px)` }}
    >
      <span role="cell" className="flex h-full min-h-8 items-start">
        <span className="mr-1 h-full w-1.5 shrink-0" style={{ background: COLOURS[log.severity_text] ?? COLOURS.trace }} title={log.severity_text}>
          <span className="sr-only">{log.severity_text}</span>
        </span>
        <span className="flex h-8 w-6 items-center" onClickCapture={(event) => (isRange.current = event.shiftKey)}>
          <PickBox
            label={`Select log of ${formatLogTime(log.timestamp, timeZone)}`}
            checked={isSelected}
            onChange={(on) => props.onSelect(on, isRange.current)}
          />
        </span>
        <span className="flex h-8 items-center">
          <button
            type="button"
            aria-expanded={isOpen}
            aria-label={`Open log of ${formatLogTime(log.timestamp, timeZone)}`}
            onClick={props.onOpen}
            className="flex size-6 items-center justify-center rounded-sm text-muted hover:bg-sunken hover:text-text"
          >
            <ChevronRight size={14} aria-hidden className={cx('transition-transform', isOpen && 'rotate-90')} />
          </button>
        </span>
      </span>
      {columns.map(({ id }) => (
        <span key={id} role="cell" className="min-w-0 truncate px-2 py-2">
          <Value log={log} id={id} timeZone={timeZone} />
        </span>
      ))}
      <span
        ref={message}
        role="cell"
        data-message={log.uuid}
        className={cx(
          'min-w-0 px-2 py-2',
          json !== null || isWrapped ? 'break-all whitespace-pre-wrap' : 'overflow-hidden whitespace-pre',
        )}
      >
        {/* Without line breaks, a text of several lines is still one row. */}
        {json !== null || isWrapped ? text : text.replaceAll('\n', ' ')}
      </span>
      {(isNear || isCursor) && (
        <span role="cell" className="absolute top-0.5 right-2 max-sm:hidden">
          <RowActions
            log={log}
            isPinned={props.isPinned}
            isPretty={isPretty}
            isWrapped={isWrapped}
            onOpen={props.onOpen}
            onPretty={props.onPretty}
            onPin={props.onPin}
            onContext={props.onContext}
            onScroll={(by) => message.current?.scrollBy({ left: by * 240 })}
          />
        </span>
      )}
    </div>
  )
}

function Value({ log, id, timeZone }: { log: Log; id: string; timeZone: string }) {
  if (id === 'timestamp') return <span className="tabular-nums">{formatLogTime(log.timestamp, timeZone)}</span>
  if (id === 'person' || id === 'session') return <Identity log={log} id={id} />
  const value = valueOf(log, id)
  return value === '' ? <span className="text-muted">–</span> : <span title={value}>{value}</span>
}

function Identity({ log, id }: { log: Log; id: 'person' | 'session' }) {
  const value = useIdentity(log)[id]
  if (value === null) return <span className="text-muted">–</span>
  return id === 'person' ? <PersonName person={{ distinctId: value }} /> : <span title={value}>{value}</span>
}
