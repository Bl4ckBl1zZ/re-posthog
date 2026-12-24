import { type KeyboardEvent, type PointerEvent, useMemo, useRef, useState } from 'react'

import { cx } from '@/lib/cx'
import { formatCompact, formatNumber } from '@/lib/format'

import type { Heatmap } from './api'
import { formatBucket, nextBucket } from './format'
import { between } from './time-range'
import { ChartTip, Highlight, Ticks, tickOf, useSpanSelect } from './volume-chart'

/** The spread of durations: how it changes over time, and as a whole. */

export interface Durations {
  /** Nanoseconds. */
  min: number
  max: number
}

/** All buckets from the shortest to the longest one, also those without spans. */
export function bucketsOf(found: readonly number[]): number[] {
  if (found.length === 0) return []
  const last = Math.max(...found)
  const buckets: number[] = []
  for (let bucket = Math.max(1, Math.min(...found)); bucket <= last && buckets.length < 60; bucket = nextBucket(bucket)) buckets.push(bucket)
  return buckets
}

interface Place {
  x: number
  y: number
}

/** Darker where more spans were. Dragging over an area takes its times and durations. */
export function LatencyHeatmap({
  data,
  timeZone,
  loading,
  onSelect,
}: {
  data: Heatmap
  timeZone: string
  loading: boolean
  onSelect: (range: ReturnType<typeof between>, durations: Durations) => void
}) {
  const area = useRef<HTMLDivElement>(null)
  const [hover, setHover] = useState<Place | null>(null)
  const [drag, setDrag] = useState<{ start: Place; end: Place } | null>(null)
  const { step } = data
  const start = Math.floor(Date.parse(data.from) / 1000 / step) * step
  const columns = Math.max(1, Math.min(2000, Math.ceil((Date.parse(data.to) / 1000 - start) / step)))
  const { buckets, cells, most } = useMemo(() => {
    const cellMap = new Map(data.results.map((cell) => [`${(cell.time - start) / step}:${cell.bucket_ns}`, cell]))
    return {
      buckets: bucketsOf(data.results.map(({ bucket_ns }) => bucket_ns)),
      cells: cellMap,
      most: Math.max(1, ...data.results.map(({ count }) => count)),
    }
  }, [data, start, step])
  const rows = buckets.length
  const at = (event: PointerEvent): Place => {
    const box = area.current?.getBoundingClientRect()
    if (!box || box.width === 0 || box.height === 0) return { x: 0, y: 0 }
    const part = (value: number, size: number, count: number) => Math.min(count - 1, Math.max(0, Math.floor((value / size) * count)))
    // The shortest are at the bottom.
    return { x: part(event.clientX - box.left, box.width, columns), y: rows - 1 - part(event.clientY - box.top, box.height, rows) }
  }
  const pick = (a: Place, b: Place) => {
    const [left, right] = [Math.min(a.x, b.x), Math.max(a.x, b.x)]
    const [low, high] = [Math.min(a.y, b.y), Math.max(a.y, b.y)]
    onSelect(between((start + left * step) * 1000, (start + (right + 1) * step) * 1000), { min: buckets[low]!, max: nextBucket(buckets[high]!) })
  }
  const shown = hover && cells.get(`${hover.x}:${buckets[hover.y]}`)
  const box = drag && {
    left: Math.min(drag.start.x, drag.end.x),
    right: Math.max(drag.start.x, drag.end.x) + 1,
    low: Math.min(drag.start.y, drag.end.y),
    high: Math.max(drag.start.y, drag.end.y) + 1,
  }
  return (
    <div className={cx('flex gap-2 transition-opacity', loading && 'opacity-60')}>
      <div aria-hidden className="flex w-12 shrink-0 flex-col justify-between text-right text-xs text-muted tabular-nums">
        <span>{formatBucket(nextBucket(buckets.at(-1) ?? 1))}</span>
        <span className="pb-5">{formatBucket(buckets[0] ?? 0)}</span>
      </div>
      <div className="min-w-0 flex-1">
        <div
          ref={area}
          role="img"
          aria-label={`Latency heatmap: ${formatNumber(data.results.reduce((sum, { count }) => sum + count, 0))} spans`}
          className="relative h-32 cursor-crosshair touch-pan-y border-b border-line select-none"
          onPointerDown={(event) => {
            if (event.button !== 0) return
            event.preventDefault()
            event.currentTarget.setPointerCapture(event.pointerId)
            setDrag({ start: at(event), end: at(event) })
          }}
          onPointerMove={(event) => {
            const place = at(event)
            setHover(place)
            setDrag((before) => before && { ...before, end: place })
          }}
          onPointerUp={() => {
            if (drag) pick(drag.start, drag.end)
            setDrag(null)
          }}
          onPointerCancel={() => setDrag(null)}
          onPointerLeave={() => setHover(null)}
        >
          <svg viewBox={`0 0 ${columns} ${rows}`} preserveAspectRatio="none" className="absolute inset-0 size-full">
            {[...cells].map(([key, cell]) => {
              const y = buckets.indexOf(cell.bucket_ns)
              if (y < 0) return null
              return (
                <rect
                  key={key}
                  x={(cell.time - start) / step}
                  y={rows - 1 - y}
                  width={1}
                  height={1}
                  // Single slow spans matter most, so they must be seen.
                  opacity={0.2 + 0.8 * (Math.log(cell.count + 1) / Math.log(most + 1))}
                  className={cell.error_count > 0 ? 'fill-danger' : 'fill-accent'}
                />
              )
            })}
          </svg>
          {box && (
            <span
              aria-hidden
              className="pointer-events-none absolute border border-accent bg-accent/25"
              style={{
                left: `${(box.left / columns) * 100}%`,
                right: `${(1 - box.right / columns) * 100}%`,
                bottom: `${(box.low / rows) * 100}%`,
                top: `${(1 - box.high / rows) * 100}%`,
              }}
            />
          )}
          {hover && !drag && (
            <ChartTip at={(hover.x + 0.5) / columns}>
              <p className="font-medium">{tickOf((start + hover.x * step) * 1000, step * 1000, 2 * 86_400_000, timeZone)}</p>
              <p>
                {formatBucket(buckets[hover.y] ?? 0)} – {formatBucket(nextBucket(buckets[hover.y] ?? 0))}
              </p>
              <p className="text-muted">
                {formatNumber(shown?.count ?? 0)} spans{shown && shown.error_count > 0 && `, ${formatNumber(shown.error_count)} failed`}
              </p>
            </ChartTip>
          )}
        </div>
        <Ticks labels={[start, start + (columns / 2) * step, start + columns * step].map((time) => tickOf(time * 1000, step * 1000, columns * step * 1000, timeZone))} />
      </div>
    </div>
  )
}

/** How many spans took how long. Dragging over it chooses durations. */
export function LatencyHistogram({
  results,
  chosen,
  loading,
  onSelect,
}: {
  results: readonly { bucket_ns: number; count: number }[]
  chosen: Durations | null
  loading: boolean
  onSelect: (durations: Durations) => void
}) {
  const buckets = useMemo(() => {
    const counts = new Map<number, number>()
    for (const { bucket_ns, count } of results) counts.set(bucket_ns, (counts.get(bucket_ns) ?? 0) + count)
    return bucketsOf([...counts.keys()]).map((start) => ({ start, count: counts.get(start) ?? 0 }))
  }, [results])
  const pick = (first: number, last: number) => onSelect({ min: buckets[first]!.start, max: nextBucket(buckets[last]!.start) })
  const { area, hover, selected, handlers } = useSpanSelect(buckets.length, pick)
  const most = Math.max(1, ...buckets.map(({ count }) => count))
  const shown = hover === null ? undefined : buckets[hover]
  const from = chosen ? buckets.findIndex(({ start }) => start >= chosen.min) : -1
  const isIn = ({ start }: { start: number }) => chosen === null || (start >= chosen.min && start < chosen.max)
  const count = buckets.length
  const onKeyDown = (event: KeyboardEvent) => {
    const by = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0
    if (by === 0 || count === 0) return
    event.preventDefault()
    const next = from < 0 ? 0 : Math.min(count - 1, Math.max(0, from + by))
    pick(next, next)
  }
  return (
    <div className={cx('flex gap-2 transition-opacity', loading && 'opacity-60')}>
      <div aria-hidden className="flex w-8 shrink-0 flex-col justify-between pb-5 text-right text-xs text-muted tabular-nums">
        <span>{formatCompact(most)}</span>
        <span>0</span>
      </div>
      <div className="min-w-0 flex-1">
        <div
          ref={area}
          role="slider"
          tabIndex={0}
          aria-label="Latency distribution"
          aria-valuemin={0}
          aria-valuemax={Math.max(0, count - 1)}
          aria-valuenow={Math.max(0, from)}
          aria-valuetext={chosen ? `${formatBucket(chosen.min)} to ${formatBucket(chosen.max)}` : 'All durations'}
          onKeyDown={onKeyDown}
          className="relative flex h-32 cursor-crosshair touch-pan-y items-end border-b border-line select-none"
          {...handlers}
        >
          {buckets.map((bucket, index) => (
            <span key={bucket.start} className={cx('flex h-full min-w-0 flex-1 items-end px-px', index === hover && 'bg-sunken')}>
              <span
                className={cx('w-full bg-accent', !isIn(bucket) && 'opacity-30')}
                style={{ height: bucket.count === 0 ? 0 : `max(2px, ${(bucket.count / most) * 100}%)` }}
              />
            </span>
          ))}
          {selected && <Highlight isStrong from={selected.first / count} to={(selected.last + 1) / count} />}
          {shown && hover !== null && (
            <ChartTip at={(hover + 0.5) / count}>
              <p className="font-medium">
                {formatBucket(shown.start)} – {formatBucket(nextBucket(shown.start))}
              </p>
              <p className="text-muted">{formatNumber(shown.count)} spans</p>
            </ChartTip>
          )}
        </div>
        <Ticks
          labels={[buckets[0], buckets[Math.floor(count / 2)], buckets.at(-1)].map((bucket) => (bucket ? formatBucket(bucket.start) : ''))}
        />
      </div>
    </div>
  )
}

/** The filter of spans for durations. */
export const durationFilters = ({ min, max }: Durations) => [
  { key: 'duration_nano', type: 'span' as const, operator: 'gte', value: [String(min)] },
  { key: 'duration_nano', type: 'span' as const, operator: 'lt', value: [String(max)] },
]
