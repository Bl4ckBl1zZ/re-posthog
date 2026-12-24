import { memo, type PointerEvent, useMemo, useState } from 'react'

import { cx } from '@/lib/cx'

import { formatClock } from '../format'
import type { PlayerState } from './controller'

export interface Marker {
  time: number
  isError: boolean
  /** What happened. */
  label?: string
  /** An emoji, or that somebody wrote a comment. */
  sign?: string
}

interface TimelineProps {
  state: PlayerState
  start: number
  end: number
  markers: readonly Marker[]
  onSeek: (time: number) => void
}

/** Pixels around a mark that belong to it. */
const NEAR = 6
/** So much earlier it starts, to show the cause of what was clicked. */
export const BEFORE = 1000

interface Hover {
  /** Pixels from the left. */
  place: number
  width: number
  time: number
  marker: Marker | null
}

/** Where someone used the page, what is loaded, and when something happened. */
export function Timeline({ state, start, end, markers, onSeek }: TimelineProps) {
  const { time, segments, loaded } = state
  const [hover, setHover] = useState<Hover | null>(null)
  const length = Math.max(1, end - start)
  const sorted = useMemo(() => markers.toSorted((a, b) => a.time - b.time), [markers])
  const look = (event: PointerEvent<HTMLDivElement>): Hover => {
    const box = event.currentTarget.getBoundingClientRect()
    const place = Math.min(Math.max(event.clientX - box.left, 0), box.width)
    const at = start + (place / Math.max(1, box.width)) * length
    return { place, width: box.width, time: at, marker: nearest(sorted, at, (NEAR / Math.max(1, box.width)) * length) }
  }
  return (
    <div
      className="group relative h-8 rounded-sm has-focus-visible:outline-2 has-focus-visible:outline-accent"
      onPointerMove={(event) => setHover(look(event))}
      onPointerLeave={() => setHover(null)}
      onClick={(event) => {
        // The slider has already gone to the place.
        const { marker } = look(event as unknown as PointerEvent<HTMLDivElement>)
        if (marker && event.detail > 0) onSeek(marker.time - BEFORE)
      }}
    >
      <Bars segments={segments} loaded={loaded} markers={sorted} start={start} length={length} />
      <div
        aria-hidden
        className="absolute inset-y-0 w-0.5 -translate-x-1/2 rounded-full bg-text"
        style={{ left: `${((time - start) / length) * 100}%` }}
      />
      {hover && <div aria-hidden className="absolute inset-y-1 w-px bg-muted" style={{ left: hover.place }} />}
      <input
        type="range"
        aria-label="Position"
        aria-valuetext={`${formatClock((time - start) / 1000)} of ${formatClock(length / 1000)}`}
        min={0}
        max={length}
        step={100}
        value={time - start}
        onChange={(event) => onSeek(start + Number(event.target.value))}
        className="absolute inset-0 h-full w-full cursor-pointer appearance-none opacity-0"
      />
      {hover && (
        <div
          aria-hidden
          className="pointer-events-none absolute bottom-full mb-1 max-w-64 -translate-x-1/2 truncate rounded-md bg-solid px-2 py-1 text-xs text-on-solid shadow-popup tabular-nums"
          style={{ left: Math.min(Math.max(hover.place, 32), Math.max(32, hover.width - 32)) }}
        >
          {hover.marker?.sign && <span className="mr-1">{hover.marker.sign}</span>}
          {hover.marker?.label && <span className="mr-1.5">{hover.marker.label}</span>}
          {formatClock(((hover.marker?.time ?? hover.time) - start) / 1000)}
        </div>
      )}
    </div>
  )
}

/** The mark that is the closest to a time. An error or comment is preferred to another event. */
export function nearest(markers: readonly Marker[], time: number, reach: number): Marker | null {
  let found: Marker | null = null
  let best = Infinity
  for (const marker of markers) {
    if (marker.time > time + reach) break
    const distance = Math.abs(marker.time - time)
    if (distance > reach) continue
    const cost = distance + (marker.isError || marker.sign ? 0 : reach)
    if (cost < best) [best, found] = [cost, marker]
  }
  return found
}

interface BarsProps extends Pick<PlayerState, 'segments' | 'loaded'> {
  markers: readonly Marker[]
  start: number
  length: number
}

const COLUMNS = 240

const Bars = memo(function Bars({ segments, loaded, markers, start, length }: BarsProps) {
  const place = (from: number, to: number) => ({
    left: `${(Math.max(0, from - start) / length) * 100}%`,
    width: `${(Math.max(0, Math.min(to, start + length) - Math.max(from, start)) / length) * 100}%`,
  })
  // Thousands of events would be more elements than there are pixels.
  const columns = new Map<number, { isError: boolean; sign?: string | undefined }>()
  for (const { time, isError, sign } of markers) {
    const column = Math.floor(((time - start) / length) * COLUMNS)
    if (column < 0 || column > COLUMNS) continue
    const before = columns.get(column)
    columns.set(column, { isError: isError || before?.isError === true, sign: sign ?? before?.sign })
  }
  return (
    <div aria-hidden className="absolute inset-0 overflow-hidden">
      <div className="absolute inset-x-0 top-3 h-2 rounded-full bg-sunken" />
      {loaded.map((part) => (
        <div key={part.start} className="absolute top-3 h-2 bg-line" style={place(part.start, part.end)} />
      ))}
      {segments
        .filter(({ isActive }) => isActive)
        .map((segment) => (
          <div key={segment.start} className="absolute top-3 h-2 rounded-xs bg-accent" style={place(segment.start, segment.end)} />
        ))}
      {[...columns].map(([column, { isError, sign }]) =>
        sign ? (
          <span key={column} className="absolute top-0 -translate-x-1/2 text-xs leading-none" style={{ left: `${(column / COLUMNS) * 100}%` }}>
            {sign}
          </span>
        ) : (
          <div
            key={column}
            className={cx('absolute w-0.5', isError ? 'top-0 h-2.5 bg-danger' : 'top-6 h-1.5 bg-muted')}
            style={{ left: `${(column / COLUMNS) * 100}%` }}
          />
        ),
      )}
    </div>
  )
})
