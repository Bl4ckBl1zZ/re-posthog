import type { ReactNode } from 'react'

/** Why there is no chart. */
export function Message({ children }: { children: ReactNode }) {
  return <p className="flex min-h-40 items-center justify-center px-6 text-center text-muted">{children}</p>
}

export function Notes({ notes }: { notes: readonly string[] }) {
  return notes.map((note) => (
    <p key={note} className="mb-2 text-xs text-muted">
      {note}
    </p>
  ))
}

interface AcrossProps {
  ticks: readonly number[]
  labels: readonly string[]
  at: (value: number) => number
  left: number
  right: number
  grid?: boolean
  /** The line at zero is darker. */
  border?: boolean
}

/** Lines across the chart with their numbers at the left. */
export function Across({ ticks, labels, at, left, right, grid = true, border = true }: AcrossProps) {
  return ticks.map((tick, index) => (
    <g key={tick}>
      {(grid || (border && tick === 0)) && <path d={`M${left} ${Math.round(at(tick)) + 0.5}H${right}`} stroke={border && tick === 0 ? 'var(--chart-axis)' : 'var(--chart-grid)'} />}
      <text className="muted" x={left - 8} y={at(tick)} textAnchor="end" dominantBaseline="central">
        {labels[index]}
      </text>
    </g>
  ))
}
