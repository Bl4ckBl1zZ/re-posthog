import './charts.css'
import { formatValue } from './core/format'
import { slotColor } from './core/slots'
import type { ValueFormat } from './types'

export interface SparklineProps {
  /** Accessible name, such as "Pageviews, last 30 days". */
  title: string
  data: readonly (number | null)[]
  width?: number
  height?: number
  format?: ValueFormat
  locale?: string
  /** The last value is still in progress. */
  incomplete?: boolean
}

/** A small line without axes. The numbers are in its accessible name. */
export function Sparkline({ title, data, width = 96, height = 24, format, locale, incomplete = false }: SparklineProps) {
  const values = data.filter((value) => value !== null)
  if (!values.length) return <span aria-label={`${title}: no data`}>–</span>
  const low = Math.min(0, ...values)
  const high = Math.max(0, ...values)
  const pad = 3
  const x = (index: number) => pad + (data.length > 1 ? index / (data.length - 1) : 0.5) * (width - 2 * pad)
  const y = (value: number) =>
    high === low ? height - pad : height - pad - ((value - low) / (high - low)) * (height - 2 * pad)
  const path = (from: number, to: number) => {
    let open = false
    let line = ''
    for (let index = from; index < to; index++) {
      const value = data[index] ?? null
      if (value !== null) line += `${open ? 'L' : 'M'}${x(index).toFixed(1)} ${y(value).toFixed(1)}`
      open = value !== null
    }
    return line
  }
  const text = (value: number) => formatValue(value, format, { locale })
  const end = data.findLastIndex((value) => value !== null)
  const solid = incomplete ? data.length - 1 : data.length
  const name = `${title}: from ${text(values[0]!)} to ${text(values.at(-1)!)}, lowest ${text(Math.min(...values))}, highest ${text(Math.max(...values))}`
  return (
    <svg className="chart-spark" width={width} height={height} viewBox={`0 0 ${width} ${height}`} role="img" aria-label={name}>
      <g fill="none" stroke={slotColor(0)} strokeWidth="1.5" strokeLinejoin="round">
        <path d={path(0, solid)} />
        {incomplete && <path d={path(Math.max(0, solid - 1), data.length)} strokeDasharray="2 3" />}
      </g>
      <circle cx={x(end)} cy={y(data[end]!)} r="2.5" fill={slotColor(0)} />
    </svg>
  )
}
