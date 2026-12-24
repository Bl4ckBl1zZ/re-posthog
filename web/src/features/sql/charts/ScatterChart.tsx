import { useMemo } from 'react'

import { type ChartProps, formatValue, type ResultLook } from '@/charts'
import { cell } from '@/charts/core/csv'
import { formatTicks } from '@/charts/core/format'
import { useHidden } from '@/charts/core/hooks'
import { textWidth } from '@/charts/core/measure'
import { linearScale, logScale } from '@/charts/core/scale'
import { colorOf } from '@/charts/core/slots'
import { Frame } from '@/charts/ui/Frame'
import { Legend } from '@/charts/ui/Legend'
import { type Mark, MarkPlot } from '@/charts/ui/Plot'

import { type AxisSettings, type ChartLook, record } from '../looks'
import { fitOf, type Points, settingOf } from './data'
import { Across, Message } from './parts'

interface ScatterChartProps extends ChartProps {
  sets: readonly Points[]
  /** The column on the X axis. */
  xName: string
  looks: readonly ResultLook[]
  look: ChartLook
  legend?: boolean
}

const RADIUS = 4
const rangeOf = (values: readonly number[], fromZero: boolean): [number, number] => {
  let [low, high] = fromZero ? [0, 0] : [Infinity, -Infinity]
  for (const value of values) {
    low = Math.min(low, value)
    high = Math.max(high, value)
  }
  return Number.isFinite(low) ? [low, high] : [0, 1]
}

/** Each row as a point between two numbers. */
export function ScatterChart({ sets, xName, looks, look, legend, ...chart }: ScatterChartProps) {
  const { xScale, xStartAtZero = false, showBestFit = false } = settingOf<NonNullable<ChartLook['scatter']>>(look, 'scatter')
  const left = record<AxisSettings>(look.leftYAxisSettings)
  const [isLogX, isLogY] = [xScale === 'logarithmic', left.scale === 'logarithmic']
  const hidden = useHidden(sets.map(({ name }) => name), undefined, undefined)
  const nameOf = ({ name, order }: Points) => looks[order]?.label ?? name
  const colorFor = ({ order }: Points) => colorOf({ slot: looks[order]?.slot ?? order, color: looks[order]?.color })
  const shown = useMemo(
    () =>
      sets
        .filter(({ name }) => !hidden.has(name))
        // A logarithm needs a number above 0.
        .map((set) => ({ set, points: set.points.filter(({ x, y }) => (!isLogX || x > 0) && (!isLogY || y > 0)) })),
    [sets, hidden, isLogX, isLogY],
  )
  if (sets.length === 0) return <Message>No points to plot. Pick a numeric column for each axis, and make sure some rows have a value in both.</Message>
  const all = shown.flatMap(({ points }) => points)
  const lost = sets.reduce((sum, { name, points }) => sum + (hidden.has(name) ? 0 : points.length), 0) - all.length
  const format = looks[0]?.format
  const text = (value: number, order: number) => formatValue(value, looks[order]?.format)
  return (
    <Frame
      chart={chart}
      legend={
        (legend ?? false) && (
          <Legend hidden={hidden} items={sets.map((set) => ({ key: set.name, label: nameOf(set), swatch: { slot: looks[set.order]?.slot ?? set.order, color: looks[set.order]?.color, kind: 'fill' } }))} />
        )
      }
      notes={[lost > 0 && `${lost} points without a place on a logarithmic axis are left out`]}
      table={() => ({ columns: ['Series', xName, 'Value'], rows: shown.flatMap(({ set, points }) => points.map(({ x, y }) => [cell(nameOf(set)), cell(x), cell(y, text(y, set.order))])) })}
    >
      {(width, height) => {
        const yName = look.leftYAxisSettings?.label
        const bottom = height - 42
        const [lowY, highY] = rangeOf(all.map(({ y }) => y), !isLogY && left.startAtZero === true)
        const rows = Math.max(1, Math.floor(height / 60))
        const y = isLogY ? logScale(lowY, highY, bottom, 10, rows) : linearScale(lowY, highY, bottom, 10, rows)
        const labels = left.showTicks === false ? y.ticks.map(() => '') : formatTicks(y.ticks, format)
        const start = Math.max(...labels.map((label) => textWidth(label))) + (yName ? 28 : 10)
        const end = width - 14
        const [lowX, highX] = rangeOf(all.map(({ x }) => x), !isLogX && xStartAtZero)
        const columns = Math.max(1, Math.floor(width / 90))
        const x = isLogX ? logScale(lowX, highX, start, end, columns) : linearScale(lowX, highX, start, end, columns)
        const marks = shown.flatMap(({ set, points }) =>
          points.map((point): Mark => {
            const [across, down] = [x.at(point.x), y.at(point.y)]
            return {
              x: across - RADIUS - 2,
              y: down - RADIUS - 2,
              width: 2 * RADIUS + 4,
              height: 2 * RADIUS + 4,
              tip: () => ({
                title: nameOf(set),
                rows: [
                  { key: 'x', label: look.xAxisLabel || xName, value: formatValue(point.x) },
                  { key: 'y', label: nameOf(set), value: text(point.y, set.order) },
                ],
              }),
            }
          }),
        )
        /** Straight only where neither axis is logarithmic, so it is drawn in many short pieces. */
        const fitPath = (points: Points['points']) => {
          const fit = fitOf(points)
          if (!fit) return ''
          const [from, to] = rangeOf(points.map((point) => point.x), false)
          const pieces = isLogX || isLogY ? 60 : 1
          let path = ''
          for (let index = 0; index <= pieces; index++) {
            const value = isLogX ? from * (to / from) ** (index / pieces) : from + ((to - from) * index) / pieces
            const down = y.at(fit.start + fit.slope * value)
            if (Number.isFinite(down) && down >= 0 && down <= bottom + 1) path += `${path === '' ? 'M' : 'L'}${x.at(value).toFixed(1)} ${down.toFixed(1)}`
          }
          return path
        }
        return (
          <MarkPlot width={width} height={height} label={`${chart.title}. ${all.length} points.`} marks={marks} pickable={false}>
            <svg width={width} height={height} aria-hidden="true">
              <Across ticks={y.ticks} labels={labels} at={y.at} left={start} right={end} grid={left.showGridLines !== false} />
              {look.showXAxisTicks !== false && formatTicks(x.ticks, undefined).map((label, index) => (
                <text key={index} className="muted" x={x.at(x.ticks[index]!)} y={bottom + 16} textAnchor="middle">
                  {label}
                </text>
              ))}
              <text className="muted" x={(start + end) / 2} y={height - 6} textAnchor="middle">
                {look.xAxisLabel || xName}
              </text>
              {yName && (
                <text className="muted" transform={`translate(12 ${bottom / 2}) rotate(-90)`} textAnchor="middle">
                  {yName}
                </text>
              )}
              {shown.map(({ set, points }) => (
                <g key={set.name}>
                  {points.map((point, index) => (
                    <circle key={index} cx={x.at(point.x)} cy={y.at(point.y)} r={RADIUS} fill={colorFor(set)} fillOpacity="0.65" />
                  ))}
                  {showBestFit && <path d={fitPath(points)} stroke={colorFor(set)} strokeWidth="2" strokeDasharray="6 4" fill="none" />}
                </g>
              ))}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}
