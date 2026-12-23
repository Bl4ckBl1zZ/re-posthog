import { memo } from 'react'

import { cx } from '@/lib/cx'

import { formatClock } from '../format'
import type { PlayerState } from './controller'

export interface Marker {
  time: number
  isError: boolean
}

interface TimelineProps {
  state: PlayerState
  start: number
  end: number
  markers: readonly Marker[]
  onSeek: (time: number) => void
}

/** Where someone used the page, what is loaded, and when something happened. */
export function Timeline({ state, start, end, markers, onSeek }: TimelineProps) {
  const { time, segments, loaded } = state
  const length = Math.max(1, end - start)
  return (
    <div className="relative h-8 rounded-sm has-focus-visible:outline-2 has-focus-visible:outline-accent">
      <Bars segments={segments} loaded={loaded} markers={markers} start={start} length={length} />
      <div
        aria-hidden
        className="absolute inset-y-0 w-0.5 -translate-x-1/2 rounded-full bg-text"
        style={{ left: `${((time - start) / length) * 100}%` }}
      />
      <input
        type="range"
        aria-label="Position"
        aria-valuetext={`${formatClock((time - start) / 1000)} of ${formatClock(length / 1000)}`}
        min={0}
        max={length}
        step={1000}
        value={time - start}
        onChange={(event) => onSeek(start + Number(event.target.value))}
        className="absolute inset-0 h-full w-full cursor-pointer appearance-none opacity-0"
      />
    </div>
  )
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
  const columns = new Map<number, boolean>()
  for (const { time, isError } of markers) {
    const column = Math.floor(((time - start) / length) * COLUMNS)
    if (column >= 0 && column <= COLUMNS) columns.set(column, isError || columns.get(column) === true)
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
      {[...columns].map(([column, isError]) => (
        <div
          key={column}
          className={cx('absolute w-0.5', isError ? 'top-0 h-2.5 bg-danger' : 'top-6 h-1.5 bg-muted')}
          style={{ left: `${(column / COLUMNS) * 100}%` }}
        />
      ))}
    </div>
  )
})
