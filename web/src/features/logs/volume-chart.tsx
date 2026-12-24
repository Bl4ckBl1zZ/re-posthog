import { ChevronDown, ChevronRight } from 'lucide-react'
import { type PointerEvent, type ReactNode, useMemo, useRef, useState } from 'react'

import { Button } from '@/components/button'
import { ErrorState, Skeleton } from '@/components/states'
import { cx } from '@/lib/cx'
import { formatCompact, formatNumber } from '@/lib/format'

import type { Bar } from './api'
import { isFlag, useStored } from './stored'
import { between } from './time-range'

/** What a level or a state means has its own colour, whichever of them are there. */
export const COLOURS: Record<string, string> = {
  trace: 'light-dark(#a3a3ad, #74747f)',
  debug: 'light-dark(#6a4ce2, #9887ef)',
  info: 'light-dark(#257de0, #338ced)',
  ok: 'light-dark(#257de0, #338ced)',
  warn: 'light-dark(#f2a600, #d28e05)',
  error: 'light-dark(#ec4647, #eb6263)',
  fatal: 'light-dark(#8c1d18, #ffb4ab)',
}

export interface Bucket {
  /** Start in milliseconds. */
  time: number
  total: number
  parts: Map<string, number>
}

/** One bucket for each time, in their order, and the length of one in milliseconds. */
export function toBuckets(bars: readonly Bar[], by: 'severity' | 'status'): { buckets: Bucket[]; step: number } {
  const buckets = new Map<number, Bucket>()
  for (const bar of bars) {
    const time = Date.parse(bar.time)
    const bucket = buckets.get(time) ?? { time, total: 0, parts: new Map<string, number>() }
    buckets.set(time, bucket)
    if (bar.count === 0) continue
    const name = bar[by] ?? ''
    bucket.parts.set(name, (bucket.parts.get(name) ?? 0) + bar.count)
    bucket.total += bar.count
  }
  const all = [...buckets.values()].sort((a, b) => a.time - b.time)
  return { buckets: all, step: all.length > 1 ? all[1]!.time - all[0]!.time : 60_000 }
}

/** The head of a chart that folds it away, which is remembered below `name`. */
export function ChartSection({
  name,
  title,
  actions,
  isPart = false,
  children,
}: {
  name: string
  title: string
  actions?: ReactNode
  /** Inside another page, that may have the same section. */
  isPart?: boolean
  children: ReactNode
}) {
  const [isFolded, setFolded] = useStored(`${name}-folded`, false, isFlag)
  const Icon = isFolded ? ChevronRight : ChevronDown
  return (
    <section role={isPart ? 'group' : undefined} aria-label={title}>
      <div className="flex items-center justify-between gap-2">
        <Button
          size="sm"
          variant="ghost"
          aria-expanded={!isFolded}
          icon={<Icon size={14} aria-hidden />}
          onClick={() => setFolded(!isFolded)}
        >
          {title}
        </Button>
        {!isFolded && actions}
      </div>
      {!isFolded && children}
    </section>
  )
}

/** Loading, error or nothing, in the height of a chart. */
export function ChartState({
  error,
  isLoading,
  isEmpty,
  onRetry,
  children,
}: {
  error: Error | null
  isLoading: boolean
  isEmpty: boolean
  onRetry: () => void
  children: ReactNode
}) {
  if (error) {
    return (
      <div className="max-h-40 overflow-y-auto">
        <ErrorState error={error} onRetry={onRetry} />
      </div>
    )
  }
  if (isLoading) return <Skeleton className="h-32" />
  if (isEmpty) return <p className="flex h-32 items-center justify-center text-muted">No results matching filters</p>
  return children
}

/** Dragging over a row of `count` equal places. Also a click, which is one place. */
export function useSpanSelect(count: number, onSelect: ((first: number, last: number) => void) | undefined) {
  const area = useRef<HTMLDivElement>(null)
  const [drag, setDrag] = useState<{ start: number; end: number } | null>(null)
  const [hover, setHover] = useState<number | null>(null)
  const at = (event: PointerEvent) => {
    const box = area.current?.getBoundingClientRect()
    if (!box || box.width === 0) return 0
    return Math.min(count - 1, Math.max(0, Math.floor(((event.clientX - box.left) / box.width) * count)))
  }
  return {
    area,
    hover,
    selected: drag && { first: Math.min(drag.start, drag.end), last: Math.max(drag.start, drag.end) },
    handlers: {
      onPointerDown: (event: PointerEvent<HTMLDivElement>) => {
        if (!onSelect || event.button !== 0 || count === 0) return
        event.preventDefault()
        event.currentTarget.setPointerCapture(event.pointerId)
        setDrag({ start: at(event), end: at(event) })
      },
      onPointerMove: (event: PointerEvent) => {
        setHover(at(event))
        setDrag((before) => before && { ...before, end: at(event) })
      },
      onPointerUp: () => {
        if (drag) onSelect?.(Math.min(drag.start, drag.end), Math.max(drag.start, drag.end))
        setDrag(null)
      },
      onPointerCancel: () => setDrag(null),
      onPointerLeave: () => setHover(null),
    },
  }
}

/** The part of a chart that is chosen or in sight. Both are shares of the width. */
export function Highlight({ from, to, isStrong = false }: { from: number; to: number; isStrong?: boolean }) {
  return (
    <span
      aria-hidden
      className={cx('pointer-events-none absolute inset-y-0 rounded-sm', isStrong ? 'bg-accent/25' : 'bg-accent/10 ring-1 ring-accent/40')}
      style={{ left: `${from * 100}%`, width: `${Math.max(0.3, (to - from) * 100)}%` }}
    />
  )
}

/** Floats next to the place that the pointer is at. */
export function ChartTip({ at, children }: { at: number; children: ReactNode }) {
  return (
    <div
      role="presentation"
      className={cx(
        'pointer-events-none absolute top-0 z-10 rounded-md border border-line bg-raised px-2 py-1 text-xs whitespace-nowrap shadow-popup',
        at > 0.5 && '-translate-x-full',
      )}
      style={{ left: `calc(${at * 100}% + ${at > 0.5 ? '-0.75rem' : '0.75rem'})` }}
    >
      {children}
    </div>
  )
}

/** `14:03`, with the day when the chart covers several. */
export function tickOf(time: number, step: number, length: number, timeZone: string): string {
  const hasDay = length > 86_400_000
  return new Intl.DateTimeFormat('en-GB', {
    timeZone,
    ...(hasDay && { day: 'numeric', month: 'short' }),
    ...(step < 86_400_000 && { hour: '2-digit', minute: '2-digit' }),
    ...(step < 60_000 && { second: '2-digit' }),
  }).format(time)
}

export function Ticks({ labels }: { labels: string[] }) {
  return (
    <div aria-hidden className="flex justify-between pt-1 text-xs text-muted tabular-nums">
      {labels.map((label, index) => (
        <span key={index}>{label}</span>
      ))}
    </div>
  )
}

/** Bars over time in the colours of their parts. Dragging over them or a click on one narrows the time. */
export function VolumeChart({
  label,
  bars,
  by,
  order,
  timeZone,
  loading,
  onZoom,
  visible,
}: {
  label: string
  bars: readonly Bar[]
  by: 'severity' | 'status'
  /** The parts from the bottom to the top. */
  order: readonly string[]
  timeZone: string
  loading: boolean
  onZoom?: ((range: { date_from: string | null; date_to: string | null }) => void) | undefined
  /** Times in milliseconds of the first and last row that the list shows. */
  visible?: { from: number; to: number } | null | undefined
}) {
  const { buckets, step } = useMemo(() => toBuckets(bars, by), [bars, by])
  const { area, hover, selected, handlers } = useSpanSelect(
    buckets.length,
    onZoom && ((first, last) => onZoom(between(buckets[first]!.time, buckets[last]!.time + step))),
  )
  const most = Math.max(1, ...buckets.map(({ total }) => total))
  const count = buckets.length
  const total = buckets.reduce((sum, bucket) => sum + bucket.total, 0)
  const start = buckets[0]?.time ?? 0
  const length = count * step
  const share = (time: number) => Math.min(1, Math.max(0, (time - start) / length))
  const rank = (name: string) => (order.includes(name) ? order.indexOf(name) : order.length)
  const shown = hover === null ? undefined : buckets[hover]
  const middle = buckets[Math.floor(count / 2)]
  return (
    <div className={cx('transition-opacity', loading && 'opacity-60')}>
      <div className="flex gap-2">
        <div aria-hidden className="flex w-8 shrink-0 flex-col justify-between text-right text-xs text-muted tabular-nums">
          <span>{formatCompact(most)}</span>
          <span>0</span>
        </div>
        <div className="min-w-0 flex-1">
          <div
            ref={area}
            role="img"
            aria-label={`${label}: ${formatNumber(total)}`}
            className={cx('relative h-32 touch-pan-y border-b border-line select-none', onZoom && 'cursor-crosshair')}
            {...handlers}
          >
            <div className="flex h-full items-end">
              {buckets.map((bucket, index) => (
                <div
                  key={bucket.time}
                  className={cx('flex h-full min-w-0 flex-1 flex-col-reverse px-px', index === hover && 'bg-sunken')}
                >
                  {[...bucket.parts]
                    .sort(([a], [b]) => rank(a) - rank(b))
                    .map(([name, value]) => (
                      <span
                        key={name}
                        className="block w-full shrink-0"
                        // A few errors among many others must still be seen.
                        style={{ height: `max(2px, ${(value / most) * 100}%)`, background: COLOURS[name] ?? COLOURS.trace }}
                      />
                    ))}
                </div>
              ))}
            </div>
            {visible && !selected && length > 0 && <Highlight from={share(visible.from)} to={share(visible.to + 1)} />}
            {selected && <Highlight isStrong from={selected.first / count} to={(selected.last + 1) / count} />}
            {shown && hover !== null && (
              <ChartTip at={(hover + 0.5) / count}>
                <p className="font-medium">
                  {tickOf(shown.time, step, 2 * 86_400_000, timeZone)} – {tickOf(shown.time + step, step, 0, timeZone)}
                </p>
                {shown.parts.size === 0 && <p className="text-muted">Nothing</p>}
                {[...shown.parts]
                  .sort(([a], [b]) => rank(b) - rank(a))
                  .map(([name, value]) => (
                    <p key={name} className="flex items-center gap-1.5">
                      <span className="size-2 rounded-full" style={{ background: COLOURS[name] ?? COLOURS.trace }} />
                      <span className="flex-1">{name}</span>
                      <span className="pl-3 tabular-nums">{formatNumber(value)}</span>
                    </p>
                  ))}
              </ChartTip>
            )}
          </div>
          {count > 0 && (
            <Ticks
              labels={[
                tickOf(start, step, length, timeZone),
                ...(middle && count > 4 ? [tickOf(middle.time, step, length, timeZone)] : []),
                tickOf(start + length, step, length, timeZone),
              ]}
            />
          )}
        </div>
      </div>
    </div>
  )
}
