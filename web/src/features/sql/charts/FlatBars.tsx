import { type ChartProps, formatValue, type GoalLine, type TrendResult } from '@/charts'
import { barPath } from '@/charts/BarChart'
import { cell } from '@/charts/core/csv'
import { formatTicks } from '@/charts/core/format'
import { useHidden } from '@/charts/core/hooks'
import { textWidth, truncate } from '@/charts/core/measure'
import { linearScale, logScale } from '@/charts/core/scale'
import { colorOf } from '@/charts/core/slots'
import type { ValueTextLook } from '@/charts/types'
import { Frame } from '@/charts/ui/Frame'
import { Legend } from '@/charts/ui/Legend'
import { type Mark, MarkPlot } from '@/charts/ui/Plot'

import { type AxisSettings, type ChartLook, record } from '../looks'

export interface FlatGroup {
  /** At the left of its bars. */
  name: string
  /** One for each column of numbers, always in the same order. */
  bars: readonly TrendResult[]
}

interface FlatBarsProps extends ChartProps {
  groups: readonly FlatGroup[]
  look: ChartLook
  /** Lines from top to bottom, at a value. */
  goals: readonly GoalLine[]
  valueLook?: ValueTextLook | undefined
  legend: boolean
}

/** Bars from left to right, one group for each row, with a bar for each column of numbers. */
export function FlatBars({ groups, look, goals, valueLook = {}, legend, ...chart }: FlatBarsProps) {
  const axis = record<AxisSettings>(look.leftYAxisSettings)
  const isLog = axis.scale === 'logarithmic'
  const first = groups[0]?.bars ?? []
  const nameOf = (order: number) => first[order]?.look?.label ?? first[order]?.label ?? ''
  const hidden = useHidden(first.map((_, order) => String(order)), undefined, undefined)
  const shown = first.map((_, order) => order).filter((order) => !hidden.has(String(order)))
  const valueOf = (group: FlatGroup, order: number) => group.bars[order]?.aggregated_value ?? null
  const text = (value: number | null, order: number) => formatValue(value, first[order]?.look?.format)
  const slotOf = (group: FlatGroup, order: number) => ({ slot: group.bars[order]?.look?.slot ?? order, color: group.bars[order]?.look?.color })
  const hasText = (group: FlatGroup, order: number) => group.bars[order]?.look?.showValues ?? look.showValuesOnSeries === true
  const values = groups.flatMap((group) => shown.map((order) => valueOf(group, order))).filter((value) => value !== null)
  const [least, most] = [values.reduce((a, b) => Math.min(a, b), 0), values.reduce((a, b) => Math.max(a, b), 0)]
  const lines = goals.filter(({ value, displayIfCrossed }) => (!isLog || value > 0) && (!displayIfCrossed || most >= value))
  const lost = isLog ? values.filter((value) => value <= 0).length : 0
  return (
    <Frame
      chart={chart}
      empty={groups.every(({ bars }) => bars.every(({ aggregated_value }) => (aggregated_value ?? null) === null))}
      legend={legend && <Legend hidden={hidden} items={first.map((_, order) => ({ key: String(order), label: nameOf(order), swatch: { slot: first[order]?.look?.slot ?? order, color: first[order]?.look?.color, kind: 'fill' } }))} />}
      notes={[lost > 0 && `Without a place on a logarithmic axis: ${lost}`]}
      table={() => ({
        columns: ['Name', ...first.map((_, order) => nameOf(order))],
        rows: groups.map((group) => [cell(group.name), ...first.map((_, order) => cell(valueOf(group, order), text(valueOf(group, order), order)))]),
      })}
    >
      {(width, height) => {
        const valueName = axis.label || undefined
        const rowName = look.xAxisLabel || undefined
        const count = Math.max(1, shown.length)
        const foot = 24 + (valueName ? 16 : 0)
        // Room for the names of lines, which would else be over the first bar.
        const head = lines.some(({ hidesLabel }) => !hidesLabel) ? 18 : 0
        const pitch = Math.max(count * 14 + 10, (height - foot - head) / Math.max(1, groups.length))
        const space = pitch * Math.min(0.9, Math.max(0, look.barGap ?? 0.2))
        const thick = Math.max(2, (pitch - space) / count - (count > 1 ? 1 : 0))
        const tall = Math.max(head + groups.length * pitch + foot, height)
        const floor = tall - foot
        const names = groups.map(({ name }) => (look.showXAxisTicks === false ? '' : truncate(name, Math.min(260, width * 0.35), textWidth)))
        const left = names.reduce((widest, name) => Math.max(widest, textWidth(name)), 0) + 12 + (rowName ? 18 : 0)
        const size = valueLook.size ?? 12
        const room = groups.reduce((widest, group) => shown.reduce((own, order) => (hasText(group, order) ? Math.max(own, (textWidth(text(valueOf(group, order), order)) * size) / 12) : own), widest), 0) + 12
        const [start, end] = [left + (least < 0 ? room : 0), Math.max(width - room, left + 20)]
        const marksAt = Math.max(1, Math.floor(width / 90))
        const format = first[shown[0] ?? 0]?.look?.format
        const all = [...values, ...lines.map(({ value }) => value)]
        const above = all.filter((value) => value > 0)
        const [low, high] = [all.reduce((a, b) => Math.min(a, b), 0), all.reduce((a, b) => Math.max(a, b), 0)]
        const scale = isLog
          ? logScale(above.reduce((a, b) => Math.min(a, b), Infinity) * 0.999, above.reduce((a, b) => Math.max(a, b), 0), start, end, marksAt)
          : linearScale(low, high, start, end, marksAt, format)
        const ticks = formatTicks(scale.ticks, format)
        const marks: Mark[] = []
        const bars = groups.map((group, row) => {
          const top = head + row * pitch + space / 2
          return (
            <g key={row}>
              <text x={left - 10} y={top + (pitch - space) / 2} textAnchor="end" dominantBaseline="central">
                {names[row]}
              </text>
              {shown.map((order, place) => {
                const value = valueOf(group, order)
                const to = value === null ? NaN : scale.at(value)
                if (value === null || Number.isNaN(to)) return null
                const box = { x: Math.min(scale.base, to), y: top + place * (thick + (count > 1 ? 1 : 0)), width: Math.max(1, Math.abs(to - scale.base)), height: thick }
                marks.push({
                  ...box,
                  x: 0,
                  width,
                  path: barPath(box, value < 0 ? 'left' : 'right'),
                  anchor: { x: to, y: box.y + thick / 2 },
                  tip: () => ({
                    title: group.name,
                    rows: shown.map((one) => ({
                      key: String(one),
                      label: nameOf(one),
                      value: text(valueOf(group, one), one),
                      active: one === order,
                      ...(count > 1 && { swatch: { ...slotOf(group, one), kind: 'fill' as const } }),
                    })),
                  }),
                })
                return (
                  <g key={order}>
                    <path data-bar d={barPath(box, value < 0 ? 'left' : 'right')} fill={colorOf(slotOf(group, order))} />
                    {hasText(group, order) && <ValueText look={valueLook} text={text(value, order)} fill={colorOf(slotOf(group, order))} from={scale.base} to={to} y={box.y + thick / 2} />}
                  </g>
                )
              })}
            </g>
          )
        })
        const said = lines.map(({ label, value }) => `${label}: ${formatValue(value, format)}`)
        return (
          <MarkPlot width={width} height={tall} label={[`${chart.title}. ${marks.length} bars.`, ...said].join(' ')} marks={marks} pickable={false}>
            <svg width={width} height={tall} aria-hidden="true">
              {scale.ticks.map((tick, index) => (
                <g key={tick}>
                  {axis.showGridLines !== false && <path d={`M${Math.round(scale.at(tick)) + 0.5} ${head}V${floor}`} stroke="var(--chart-grid)" />}
                  {axis.showTicks !== false && (
                    <text className="muted" x={scale.at(tick)} y={floor + 15} textAnchor="middle">
                      {ticks[index]}
                    </text>
                  )}
                </g>
              ))}
              {look.showYAxisBorder !== false && <path d={`M${left} ${Math.round(floor) - 0.5}H${end}`} stroke="var(--chart-axis)" />}
              {look.showXAxisBorder !== false && <path d={`M${Math.round(scale.base) + 0.5} ${head}V${floor}`} stroke="var(--chart-axis)" />}
              {valueName && (
                <text className="muted" x={(start + end) / 2} y={tall - 5} textAnchor="middle">
                  {valueName}
                </text>
              )}
              {rowName && (
                <text className="muted" transform={`translate(12 ${floor / 2}) rotate(-90)`} textAnchor="middle">
                  {rowName}
                </text>
              )}
              {bars}
              {lines.map(({ label, value, color, hidesLabel, labelAt }, index) => {
                const x = scale.at(value)
                // At the end of the chart the name goes to the other side of its line.
                const isLate = x + 6 + textWidth(label) > width
                return (
                  <g key={index} data-goal>
                    <path d={`M${x} ${head}V${floor}`} stroke={color ?? 'var(--color-muted)'} strokeWidth={1.5} strokeDasharray="6 4" />
                    {!hidesLabel && (
                      <text x={x + (isLate ? -4 : 4)} y={labelAt === 'start' ? floor - 6 : 12} textAnchor={isLate ? 'end' : 'start'} style={{ paintOrder: 'stroke', stroke: 'var(--color-surface)', strokeWidth: 4 }}>
                        {label}
                      </text>
                    )}
                  </g>
                )
              })}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}

/** A value at the end of a bar, or in it. */
function ValueText({ look, text, fill, from, to, y }: { look: ValueTextLook; text: string; fill: string; from: number; to: number; y: number }) {
  const { size = 12, rotation = 0, background = false } = look
  const wide = (textWidth(text) * size) / 12 + 8
  const isIn = look.position === 'center' && Math.abs(to - from) >= wide
  const x = isIn ? (from + to) / 2 : to + (to < from ? -1 : 1) * (wide / 2 + 2)
  return (
    <g transform={`translate(${x} ${y}) rotate(${rotation})`}>
      {background && <rect data-value-box x={-wide / 2} y={-size / 2 - 2} width={wide} height={size + 4} rx={3} fill={look.backgroundColor ?? fill} />}
      <text textAnchor="middle" dominantBaseline="central" style={{ fontSize: size, fill: look.color ?? (background ? 'var(--color-surface)' : 'var(--color-text)') }}>
        {text}
      </text>
    </g>
  )
}
