import { useId, useMemo, type ReactNode } from 'react'
import { barPath } from './BarChart'
import { cell, type TableData } from './core/csv'
import { formatDuration, formatShare, formatValue } from './core/format'
import { useHidden } from './core/hooks'
import { textWidth, truncate } from './core/measure'
import { PREVIOUS_ALPHA } from './core/slots'
import { readFunnel, sortFunnel, type FunnelBar, type FunnelGroup } from './funnel'
import type { ChartProps, FunnelPoint, FunnelStepsResult, LegendProps } from './types'
import { Frame } from './ui/Frame'
import { Legend } from './ui/Legend'
import { MarkPlot, type Mark } from './ui/Plot'
import { slotFill, Textures } from './ui/Swatch'

export interface FunnelChartProps extends ChartProps, LegendProps {
  results: FunnelStepsResult
  /** `right`: steps as columns from left to right. `down`: steps as rows. Default right. */
  direction?: 'right' | 'down'
  /** Places of the steps that people can leave out, from 0. */
  optional?: readonly number[]
  /** What the percentages compare with. Default the first step. */
  reference?: 'first' | 'previous'
  /** Of the breakdown values, in PostHog's names: `-total_conversion` has the highest first. */
  order?: string | undefined
  /** `converted` tells whether the filled bar or the drop-off was clicked. */
  onPointClick?: (point: FunnelPoint) => void
  /** A button beside the name of a step, by its place from 0. */
  stepSlot?: ((step: number) => ReactNode) | undefined
}

const measure = (text: string) => textWidth(text)
const NONE: readonly number[] = []

/** Conversion per step. The hatched part of a bar is who dropped off. */
export function FunnelChart({ results, optional = NONE, direction = 'right', reference = 'first', order, onPointClick, stepSlot, ...props }: FunnelChartProps) {
  const { locale } = props
  const id = useId()
  const { names, groups } = useMemo(() => {
    const funnel = readFunnel(results, optional)
    return { ...funnel, groups: sortFunnel(funnel.groups, order) }
  }, [results, optional, order])
  const hidden = useHidden(
    [...new Set(groups.map(({ key }) => key))],
    props.hidden,
    props.onHiddenChange,
  )
  const visible = groups.filter(({ key }) => !hidden.has(key))
  const entries = groups.filter(({ key }, index) => groups.findIndex((group) => group.key === key) === index)
  const broken = entries.length > 1
  const compared = groups.some(({ previous }) => previous)
  const count = (value: number) => formatValue(value, undefined, { locale })
  const rate = (step: FunnelBar) =>
    formatShare(reference === 'first' ? step.fromFirst : step.fromPrevious, locale)
  const time = (seconds: number | null) => (seconds === null ? '–' : formatDuration(seconds, locale))

  const table = (): TableData => ({
    columns: [
      'Step',
      ...(broken ? ['Breakdown'] : []),
      ...(compared ? ['Period'] : []),
      'Reached',
      'From first step',
      'From previous step',
      'Dropped off',
      'Average time',
      'Median time',
    ],
    rows: names.flatMap((name, index) =>
      groups.flatMap(({ label, previous, steps }) => {
        const step = steps[index]
        if (!step) return []
        return [
          [
            cell(`${index + 1}. ${name}`),
            ...(broken ? [cell(label)] : []),
            ...(compared ? [cell(previous ? 'Previous' : 'Current')] : []),
            cell(step.count, count(step.count)),
            cell(step.fromFirst, formatShare(step.fromFirst, locale)),
            cell(step.fromPrevious, formatShare(step.fromPrevious, locale)),
            cell(step.dropped, count(step.dropped)),
            cell(step.average, time(step.average)),
            cell(step.median, time(step.median)),
          ],
        ]
      }),
    ),
  })

  const marksOf = (
    group: FunnelGroup,
    index: number,
    converted: Pick<Mark, 'x' | 'y' | 'width' | 'height'>,
    dropped: Pick<Mark, 'x' | 'y' | 'width' | 'height'>,
  ): Mark[] => {
    const step = group.steps[index]!
    const title = `${index + 1}. ${names[index]}${broken ? `, ${group.label}` : ''}${group.previous ? ' (previous)' : ''}`
    const mark = (box: typeof converted, isConverted: boolean): Mark => ({
      ...box,
      tip: () => ({
        title,
        rows: isConverted
          ? [
              { key: 'count', label: index ? 'Converted' : 'Entered', value: count(step.count), active: true },
              { key: 'first', label: 'From first step', value: formatShare(step.fromFirst, locale) },
              ...(index
                ? [
                    { key: 'previous', label: 'From previous step', value: formatShare(step.fromPrevious, locale) },
                    { key: 'median', label: 'Median time', value: time(step.median) },
                    { key: 'average', label: 'Average time', value: time(step.average) },
                  ]
                : []),
            ]
          : [
              { key: 'count', label: 'Dropped off', value: count(step.dropped), active: true },
              { key: 'share', label: 'Of previous step', value: formatShare(1 - step.fromPrevious, locale) },
            ],
      }),
      pick: () =>
        onPointClick?.({
          step: index,
          breakdown_value: group.breakdown_value,
          compare_label: group.previous ? 'previous' : 'current',
          converted: isConverted,
          count: isConverted ? step.count : step.dropped,
        }),
    })
    return [mark(converted, true), ...(step.dropped > 0 ? [mark(dropped, false)] : [])]
  }

  const summary = visible
    .slice(0, 4)
    .map(({ label, previous, steps }) => {
      const share = formatShare(steps.at(-1)?.fromFirst ?? 0, locale)
      return `${broken ? `${label}: ` : ''}${share} complete all steps${previous ? ' in the previous period' : ''}`
    })
    .join(', ')

  return (
    <Frame
      chart={props}
      table={table}
      empty={!names.length || groups.every(({ steps }) => !steps[0]?.count)}
      legend={
        (props.legend ?? broken) && (
          <Legend
            items={entries.map(({ key, label, slot, color }) => ({ key, label, swatch: { slot, color, kind: 'fill' } }))}
            hidden={hidden}
          />
        )
      }
      notes={['Hatched: dropped off', compared && 'Faded: previous period', reference === 'previous' && 'Percentages are of the previous step']}
    >
      {(width, height) => {
        const marks: Mark[] = []
        const bars: { key: string; track: string; drop: string; fill: string; slot: number; color: string | undefined; faded: boolean }[] = []
        const labels: ReactNode[] = []
        /** Where the names of the steps end. */
        const spots: { left: number; top: number }[] = []
        const side = stepSlot ? 26 : 0
        let size: { width: number; height: number }
        if (direction === 'right') {
          const least = Math.max(130, visible.length * 10 + 40)
          const pitch = Math.max(least, width / names.length)
          const full = Math.floor(pitch * names.length)
          const inner = full > width ? height - 14 : height
          size = { width: Math.max(width, full), height: inner }
          const bottom = inner - (compared ? 74 : 58)
          const top = 8
          const thick = Math.min(56, (pitch - 40) / Math.max(1, visible.length) - 2)
          names.forEach((name, index) => {
            const x = index * pitch
            visible.forEach((group, bar) => {
              const step = group.steps[index]
              if (!step) return
              const left = x + bar * (thick + 2)
              const y = bottom - step.fromFirst * (bottom - top)
              const from = y - (step.dropped / (group.steps[0]!.count || 1)) * (bottom - top)
              const height = Math.max(bottom - y, step.count ? 1 : 0)
              bars.push({
                key: `${index} ${group.previous} ${group.key}`,
                slot: group.slot,
                color: group.color,
                faded: group.previous,
                fill: height ? barPath({ x: left, y: bottom - height, width: thick, height }, 'up') : '',
                drop: y - from > 1 ? barPath({ x: left, y: from, width: thick, height: y - from - 1 }, 'up') : '',
                track: `M${left} ${bottom + 0.5}H${left + thick}`,
              })
              marks.push(
                ...marksOf(
                  group,
                  index,
                  // Small bars still need something to point at.
                  { x: left, y: Math.min(bottom - height, bottom - 12), width: thick, height: Math.max(height, 12) },
                  { x: left, y: from, width: thick, height: y - from },
                ),
              )
            })
            const sums = (previous: boolean) => visible.filter((group) => group.previous === previous).reduce(
              (sum, { steps }) => {
                const step = steps[index]
                const first = steps[0]
                return {
                  count: sum.count + (step?.count ?? 0),
                  first: sum.first + (first?.count ?? 0),
                  before: sum.before + (step?.base ?? 0),
                  dropped: sum.dropped + (step?.dropped ?? 0),
                }
              },
              { count: 0, first: 0, before: 0, dropped: 0 },
            )
            const rateOf = ({ count: reached, first, before }: ReturnType<typeof sums>) => {
              const base = reference === 'first' ? first : before
              return `${formatShare(base ? reached / base : 0, locale)} · ${count(reached)}`
            }
            const all = sums(false)
            // In a narrow column the rate matters more than the count, which the tooltip has.
            const previousText = (text: string) =>
              measure(`Previous ${text}`) <= pitch - 12 ? `Previous ${text}` : `Prev. ${text.split(' · ')[0]}`
            const room = pitch - 12
            const title = truncate(`${index + 1}. ${name}`, (room - side) / 1.06, measure)
            spots.push({ left: x + measure(title) * 1.06 + 4, top: bottom + 14 })
            labels.push(
              <g key={index}>
                <text x={x} y={bottom + 18} style={{ fontWeight: 600 }}>
                  {title}
                </text>
                <text x={x} y={bottom + 35}>
                  {truncate(rateOf(all), room, measure)}
                </text>
                {index > 0 && !optional.includes(index) && (
                  <text className="muted" x={x} y={bottom + 51}>
                    {truncate(`${count(all.dropped)} dropped off`, room, measure)}
                  </text>
                )}
                {compared && (
                  <text className="muted" x={x} y={bottom + (index > 0 ? 67 : 51)}>
                    {truncate(previousText(rateOf(sums(true))), room, measure)}
                  </text>
                )}
              </g>,
            )
          })
        } else {
          const thick = visible.length > 1 ? 14 : 22
          const rowHeight = 24 + visible.length * (thick + 4) + 14
          size = { width, height: Math.max(height, names.length * rowHeight) }
          const room = Math.max(
            0,
            ...visible.flatMap(({ steps }) => steps.map((step) => measure(`${rate(step)} · ${count(step.count)}`))),
          )
          const named = visible.length > 1
          const nameOf = ({ label, previous }: FunnelGroup) =>
            !broken ? (previous ? 'Previous' : 'Current') : previous ? `${truncate(label, 90, measure)} (prev.)` : label
          const left = named ? Math.min(130, Math.max(...visible.map((group) => measure(nameOf(group))))) + 10 : 0
          const span = Math.max(40, width - room - 14 - left)
          names.forEach((name, index) => {
            const y = index * rowHeight
            const title = truncate(`${index + 1}. ${name}`, (width - side) / 1.06, measure)
            spots.push({ left: measure(title) * 1.06 + 4, top: y + 10 })
            labels.push(
              <text key={index} x={0} y={y + 14} style={{ fontWeight: 600 }}>
                {title}
              </text>,
            )
            visible.forEach((group, bar) => {
              const step = group.steps[index]
              if (!step) return
              const top = y + 22 + bar * (thick + 4)
              const converted = Math.max(step.fromFirst * span, step.count ? 1 : 0)
              const drop = Math.max(0, (step.fromFirst + step.dropped / (group.steps[0]!.count || 1)) * span - converted)
              bars.push({
                key: `${index} ${group.previous} ${group.key}`,
                slot: group.slot,
                color: group.color,
                faded: group.previous,
                fill: converted ? barPath({ x: left, y: top, width: converted, height: thick }, 'right') : '',
                drop: drop > 1 ? barPath({ x: left + converted + 1, y: top, width: drop - 1, height: thick }, 'right') : '',
                track: `M${left - 0.5} ${top}V${top + thick}`,
              })
              marks.push(
                ...marksOf(
                  group,
                  index,
                  { x: left, y: top - 1, width: Math.max(converted, 12), height: thick + 2 },
                  { x: left + converted, y: top - 1, width: drop, height: thick + 2 },
                ),
              )
              labels.push(
                <g key={`${index} ${group.previous} ${group.key}`}>
                  {named && (
                    <text className="muted" x={left - 10} y={top + thick / 2} textAnchor="end" dominantBaseline="central">
                      {truncate(nameOf(group), 130, measure)}
                    </text>
                  )}
                  <text x={left + converted + drop + 8} y={top + thick / 2} dominantBaseline="central">
                    {rate(step)} · {count(step.count)}
                  </text>
                </g>,
              )
            })
          })
        }
        const plot = (
          <MarkPlot
            {...size}
            label={`${props.title}. ${names.length} steps. ${summary}.`}
            marks={marks}
            pickable={!!onPointClick}
          >
            <svg {...size} aria-hidden="true">
              <Textures id={id} slots={groups.map(({ slot }) => slot)} />
              <defs>
                <pattern id={`${id}-drop`} width="6" height="6" patternUnits="userSpaceOnUse">
                  <rect width="6" height="6" fill="var(--chart-grid)" />
                  <path d="M-1 1L1-1M0 6L6 0M5 7L7 5" stroke="var(--chart-axis)" />
                </pattern>
              </defs>
              {bars.map(({ key, track, drop, fill, slot, color, faded }) => (
                <g key={key}>
                  {drop && <path d={drop} fill={`url(#${id}-drop)`} />}
                  {fill && <path d={fill} fill={slotFill(id, slot, color)} opacity={faded ? PREVIOUS_ALPHA : 1} />}
                  <path d={track} stroke="var(--chart-axis)" />
                </g>
              ))}
              {labels}
            </svg>
          </MarkPlot>
        )
        if (!stepSlot) return plot
        return (
          <div className="chart-with-marks" style={{ width: size.width }}>
            {plot}
            {spots.map((spot, step) => (
              <span key={step} className="chart-spot" data-no-export style={spot}>
                {stepSlot(step)}
              </span>
            ))}
          </div>
        )
      }}
    </Frame>
  )
}
