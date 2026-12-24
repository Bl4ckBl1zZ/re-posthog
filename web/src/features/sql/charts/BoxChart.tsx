import { type ChartProps, formatValue, slotColor, type ValueFormat } from '@/charts'
import { cell } from '@/charts/core/csv'
import { formatTicks } from '@/charts/core/format'
import { useHidden } from '@/charts/core/hooks'
import { textWidth, truncate } from '@/charts/core/measure'
import { linearScale, logScale } from '@/charts/core/scale'
import { Frame } from '@/charts/ui/Frame'
import { Legend } from '@/charts/ui/Legend'
import { type Mark, MarkPlot } from '@/charts/ui/Plot'

import { type AxisSettings, type ChartLook, record } from '../looks'
import { BOX_PARTS, type BoxPart, type Boxes } from './data'
import { Across, Message, Notes } from './parts'

const NAMES: Record<BoxPart, string> = { min: 'Min', p25: '25th percentile', median: 'Median', mean: 'Mean', p75: '75th percentile', max: 'Max' }
const WIDEST = 48

/** A box for each row of a query that has calculated the quarters itself. */
export function BoxChart({ boxes: made, look, format, legend = false, ...chart }: ChartProps & { boxes: Boxes | string; look: ChartLook; format: ValueFormat; legend?: boolean }) {
  const axis = record<AxisSettings>(look.leftYAxisSettings)
  const isLog = axis.scale === 'logarithmic'
  const series = typeof made === 'string' ? [] : made.series
  const hidden = useHidden(series, undefined, undefined)
  if (typeof made === 'string') return <Message>{made}</Message>
  const { x: names, notes } = made
  const shown = series.map((name, order) => ({ name, order })).filter(({ name }) => !hidden.has(name))
  const wanted = made.boxes.filter(({ series: name }) => !hidden.has(name))
  // A logarithm needs a number above 0.
  const boxes = wanted.filter(({ low }) => !isLog || low > 0)
  const lost = wanted.length - boxes.length
  const text = (value: number) => formatValue(value, format)
  const isCut = boxes.some(({ min, max, low, high }) => low > min || high < max)
  return (
    <>
      <Notes notes={notes} />
      <Frame
        chart={chart}
        legend={legend && <Legend hidden={hidden} items={series.map((name, slot) => ({ key: name, label: name, swatch: { slot, kind: 'fill' } }))} />}
        notes={[lost > 0 && `Without a place on a logarithmic axis: ${lost}`, isCut && 'The lines end at 1.5 heights of the box; some values are further away', 'Dot: mean']}
        table={() => ({
          columns: ['X', 'Series', ...BOX_PARTS.map((part) => NAMES[part])],
          rows: boxes.map((box) => [cell(box.x), cell(box.series), ...BOX_PARTS.map((part) => cell(box[part], text(box[part])))]),
        })}
      >
        {(width, height) => {
          const bottom = height - 26 - (look.xAxisLabel ? 16 : 0)
          const [low, high] = boxes.length > 0 ? [Math.min(...boxes.map((box) => box.low)), Math.max(...boxes.map((box) => box.high))] : [0, 1]
          const rows = Math.max(1, Math.floor(height / 60))
          const y = isLog ? logScale(low, high, bottom, 10, rows) : linearScale(low, high, bottom, 10, rows, format)
          const labels = axis.showTicks === false ? y.ticks.map(() => '') : formatTicks(y.ticks, format)
          const left = Math.max(...labels.map((label) => textWidth(label))) + (axis.label ? 28 : 10)
          const slot = (width - 14 - left) / Math.max(1, names.length)
          const each = Math.min(WIDEST, (slot * 0.8) / Math.max(1, shown.length))
          const thick = Math.max(1, each - 2)
          // Only as many names as there is room for.
          const every = Math.max(1, Math.ceil(56 / slot))
          const drawn = boxes.map((box) => {
            const place = shown.findIndex(({ order }) => order === box.order)
            return { box, x: left + (box.place + 0.5) * slot + (place - shown.length / 2) * each + (each - thick) / 2 }
          })
          const marks = drawn.map(({ box, x }): Mark => ({
            x: x - 1,
            y: y.at(box.high) - 3,
            width: thick + 2,
            height: y.at(box.low) - y.at(box.high) + 6,
            anchor: { x: x + thick / 2, y: y.at(box.median) },
            tip: () => ({
              title: box.x,
              rows: BOX_PARTS.toReversed().map((part) => ({ key: part, label: NAMES[part], value: text(box[part]) })),
              notes: series.length > 1 ? [box.series] : [],
            }),
          }))
          return (
            <MarkPlot width={width} height={height} label={`${chart.title}. ${boxes.length} boxes.`} marks={marks} pickable={false}>
              <svg width={width} height={height} aria-hidden="true">
                <Across ticks={y.ticks} labels={labels} at={y.at} left={left} right={width - 14} grid={axis.showGridLines !== false} border={false} />
                {look.showXAxisBorder !== false && <path d={`M${left} ${Math.round(bottom) + 0.5}H${width - 14}`} stroke="var(--chart-axis)" />}
                {look.showYAxisBorder !== false && <path d={`M${Math.round(left) + 0.5} 10V${bottom}`} stroke="var(--chart-axis)" />}
                {axis.label && (
                  <text className="muted" transform={`translate(12 ${bottom / 2}) rotate(-90)`} textAnchor="middle">
                    {axis.label}
                  </text>
                )}
                {look.xAxisLabel && (
                  <text className="muted" x={(left + width - 14) / 2} y={height - 6} textAnchor="middle">
                    {look.xAxisLabel}
                  </text>
                )}
                {drawn.map(({ box, x }) => {
                  const [center, cap] = [x + thick / 2, thick / 4]
                  const [top, end] = [y.at(box.p75), y.at(box.p25)]
                  const color = slotColor(box.order)
                  return (
                    <g key={`${box.order} ${box.place}`} data-box>
                      <path d={`M${center} ${y.at(box.high)}V${top}M${center} ${end}V${y.at(box.low)}M${center - cap} ${y.at(box.high)}h${cap * 2}M${center - cap} ${y.at(box.low)}h${cap * 2}`} stroke={color} strokeWidth="1.5" />
                      <rect x={x} y={top} width={thick} height={Math.max(1, end - top)} rx={Math.min(3, thick / 4)} fill={color} />
                      <path d={`M${x} ${y.at(box.median)}h${thick}`} stroke="var(--color-surface)" strokeWidth="2" />
                      {box.mean >= box.low && box.mean <= box.high && thick >= 6 && <circle cx={center} cy={y.at(box.mean)} r="3" fill="var(--color-surface)" stroke="var(--color-text)" />}
                    </g>
                  )
                })}
                {names.map((name, index) =>
                  look.showXAxisTicks !== false && index % every === 0 ? (
                    <text key={name} className="muted" x={left + (index + 0.5) * slot} y={bottom + 18} textAnchor="middle">
                      {truncate(name, slot * every - 8, textWidth)}
                    </text>
                  ) : null,
                )}
              </svg>
            </MarkPlot>
          )
        }}
      </Frame>
    </>
  )
}
