import type { ReactNode } from 'react'

import type { CardId } from './kinds'

const LINE = { fill: 'none', stroke: 'var(--color-accent)', strokeWidth: 2, strokeLinecap: 'round', strokeLinejoin: 'round' } as const
const SOFT = 'color-mix(in srgb, var(--color-accent) 22%, transparent)'
const MIDDLE = 'color-mix(in srgb, var(--color-accent) 55%, transparent)'
const FULL = 'var(--color-accent)'

const bars = (heights: number[], fill: (index: number) => string, from = 14, step = 14) =>
  heights.map((height, index) => <rect key={index} x={from + index * step} y={50 - height} width={9} height={height} rx={1.5} fill={fill(index)} />)

const DRAWINGS: Record<CardId, ReactNode> = {
  TRENDS: (
    <>
      <path d="M10 44 L28 34 L44 38 L62 22 L80 27 L110 10 V52 H10Z" fill={SOFT} />
      <path d="M10 44 L28 34 L44 38 L62 22 L80 27 L110 10" {...LINE} />
    </>
  ),
  STICKINESS: bars([38, 27, 20, 15, 11, 8, 5], (index) => (index === 0 ? FULL : MIDDLE)),
  LIFECYCLE: (
    <>
      {[16, 20, 14, 22, 18, 24].map((height, index) => (
        <g key={index}>
          <rect x={16 + index * 15} y={34 - height} width={10} height={height} rx={1.5} fill={index % 2 ? FULL : MIDDLE} />
          <rect x={16 + index * 15} y={36} width={10} height={6 + ((index * 5) % 11)} rx={1.5} fill={SOFT} />
        </g>
      ))}
    </>
  ),
  BoldNumber: (
    <text x={60} y={33} textAnchor="middle" dominantBaseline="middle" fontSize={26} fontWeight={700} fill={FULL}>
      1,234
    </text>
  ),
  ActionsTable: [0, 1, 2, 3].map((row) => (
    <g key={row}>
      <rect x={16} y={10 + row * 11} width={44 - row * 5} height={5} rx={2} fill={row === 0 ? MIDDLE : SOFT} />
      <rect x={84} y={10 + row * 11} width={20 - row * 3} height={5} rx={2} fill={row === 0 ? FULL : MIDDLE} />
    </g>
  )),
  ActionsPie: (
    <>
      <circle cx={60} cy={30} r={21} fill={SOFT} />
      <path d="M60 30 V9 A21 21 0 0 1 78.2 40.5Z" fill={FULL} />
      <path d="M60 30 L78.2 40.5 A21 21 0 0 1 49.5 48.2Z" fill={MIDDLE} />
    </>
  ),
  WorldMap: (
    <>
      <circle cx={60} cy={30} r={21} fill={SOFT} />
      <path d="M39 30 H81 M60 9 V51 M60 9 C46 20 46 40 60 51 M60 9 C74 20 74 40 60 51" {...LINE} strokeWidth={1.5} />
    </>
  ),
  FUNNELS: [44, 30, 19, 12].map((height, index) => (
    <g key={index}>
      <rect x={18 + index * 23} y={8} width={15} height={44} rx={2} fill={SOFT} />
      <rect x={18 + index * 23} y={52 - height} width={15} height={height} rx={2} fill={FULL} />
    </g>
  )),
  RETENTION: [0, 1, 2, 3].flatMap((row) =>
    Array.from({ length: 6 - row }, (_, column) => (
      <rect key={`${row} ${column}`} x={18 + column * 14.5} y={8 + row * 11.5} width={12} height={9} rx={1.5} fill={column === 0 ? FULL : column < 3 ? MIDDLE : SOFT} />
    )),
  ),
  PATHS: (
    <>
      <path d="M20 20 C45 20 40 14 60 14 M20 26 C45 26 40 42 60 42 M66 14 C85 14 82 24 100 24 M66 42 C85 42 82 32 100 30" {...LINE} stroke={MIDDLE} strokeWidth={6} opacity={0.6} />
      {[[16, 14, 22], [58, 8, 12], [58, 36, 14], [98, 18, 18]].map(([x, y, height]) => (
        <rect key={`${x} ${y}`} x={x} y={y} width={6} height={height} rx={1.5} fill={FULL} />
      ))}
    </>
  ),
  SQL: (
    <text x={16} y={20} fontSize={9} fontFamily="ui-monospace, monospace" fill={FULL}>
      <tspan>SELECT count()</tspan>
      <tspan x={16} dy={13}>
        FROM events
      </tspan>
      <tspan x={16} dy={13} fill={MIDDLE}>
        WHERE …
      </tspan>
    </text>
  ),
  JSON: null,
}

/** A small drawing of what a kind of insight looks like. */
export function Sketch({ id }: { id: CardId }) {
  return (
    <svg viewBox="0 0 120 60" className="block h-auto w-full" aria-hidden>
      {DRAWINGS[id]}
    </svg>
  )
}
