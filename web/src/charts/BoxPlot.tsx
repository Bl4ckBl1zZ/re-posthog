import { useId } from 'react'
import { cell } from './core/csv'
import { formatTicks, formatValue } from './core/format'
import { useHidden } from './core/hooks'
import { textWidth } from './core/measure'
import { linearScale } from './core/scale'
import { slotColor } from './core/slots'
import { useTimeAxis } from './series/useTimeAxis'
import type { BoxPlotResult, ChartProps, Interval, LegendProps, TimeProps, ValueFormat } from './types'
import { Frame } from './ui/Frame'
import { Legend } from './ui/Legend'
import { MarkPlot, type Mark } from './ui/Plot'
import { slotFill, Textures } from './ui/Swatch'

export interface BoxPlotProps extends ChartProps, TimeProps, LegendProps {
  /** One box per series and period, in the order of the periods. */
  results: readonly BoxPlotResult[]
  interval: Interval
  format?: ValueFormat
  /** Draw the lines to the smallest and largest value, however far away. Default false. */
  outliers?: boolean
}

const measure = (text: string) => textWidth(text)
/** The usual length of whiskers, in heights of the box. */
const REACH = 1.5
const WIDEST = 48

/** The spread of a number in each period: the middle half as a box, the median, and lines to the ends. */
export function BoxPlot({ results, interval, format, outliers = false, legend, hidden: kept, onHiddenChange, ...props }: BoxPlotProps) {
  const { locale } = props
  const id = useId()
  const series = [...new Map(results.map(({ series_index, series_label }) => [series_index, series_label]))].sort(([a], [b]) => a - b)
  const days = results.filter(({ series_index }) => series_index === series[0]?.[0]).map(({ day }) => day)
  const { axis } = useTimeAxis(days, undefined, interval, props, locale)
  const hidden = useHidden(
    series.map(([index]) => `${index}`),
    kept,
    onHiddenChange,
  )
  const shown = series.filter(([index]) => !hidden.has(`${index}`))
  const boxes = shown.flatMap(([index], place) =>
    results
      .filter(({ series_index }) => series_index === index)
      .map((box, period) => {
        const reach = (box.p75 - box.p25) * REACH
        const low = outliers ? box.min : Math.max(box.min, box.p25 - reach)
        const high = outliers ? box.max : Math.min(box.max, box.p75 + reach)
        return { ...box, place, period, low, high }
      })
      // A period without events has no spread.
      .filter(({ count }) => count > 0),
  )
  const cut = boxes.some(({ min, max, low, high }) => low > min || high < max)
  const text = (value: number) => formatValue(value, format, { locale })
  const parts = ({ max, p75, median, mean, p25, min }: BoxPlotResult) =>
    [
      ['Largest', max],
      ['Upper quarter', p75],
      ['Median', median],
      ['Average', mean],
      ['Lower quarter', p25],
      ['Smallest', min],
    ] as const
  return (
    <Frame
      chart={props}
      empty={results.every(({ count }) => count === 0)}
      legend={
        (legend ?? series.length > 1) && (
          <Legend
            hidden={hidden}
            items={series.map(([index, label]) => ({ key: `${index}`, label, swatch: { slot: index, kind: 'fill' } }))}
          />
        )
      }
      notes={[cut && 'The lines end at 1.5 heights of the box; some values are further away', 'Dot: average']}
      table={() => ({
        columns: ['Period', 'Series', 'Values', 'Smallest', 'Lower quarter', 'Median', 'Average', 'Upper quarter', 'Largest'],
        rows: series
          .filter(([index]) => !hidden.has(`${index}`))
          .flatMap(([index, label]) =>
            results
              .filter(({ series_index }) => series_index === index)
              .map((box, period) => [
                cell(axis.title(period, false)),
                cell(label),
                cell(box.count, formatValue(box.count, undefined, { locale })),
                ...[box.min, box.p25, box.median, box.mean, box.p75, box.max].map((value) =>
                  box.count ? cell(value, text(value)) : cell(null, '–'),
                ),
              ]),
          ),
      })}
    >
      {(width, height) => {
        const bottom = height - 26
        const lowest = Math.min(...boxes.map(({ low }) => low))
        const highest = Math.max(...boxes.map(({ high }) => high))
        const ends = boxes.length ? ([lowest, highest] as const) : ([0, 1] as const)
        const y = linearScale(...ends, bottom, 10, Math.max(1, Math.floor(height / 60)), format)
        const labels = formatTicks(y.ticks, format, locale)
        const left = Math.max(...labels.map(measure)) + 10
        const slot = (width - 14 - left) / Math.max(1, axis.count)
        const middle = (period: number) => left + (period + 0.5) * slot
        const each = Math.min(WIDEST, (slot * 0.8) / Math.max(1, shown.length))
        const thick = Math.max(1, each - 2)
        const drawn = boxes.map((box) => {
          const x = middle(box.period) + (box.place - shown.length / 2) * each + (each - thick) / 2
          const [top, end] = [y.at(box.p75), y.at(box.p25)]
          return { box, x, top, tall: Math.max(1, end - top) }
        })
        const marks = drawn.map(({ box, x }): Mark => {
          const [top, end] = [y.at(box.high), y.at(box.low)]
          return {
            x: x - 1,
            y: top - 3,
            width: thick + 2,
            height: end - top + 6,
            anchor: { x: x + thick / 2, y: y.at(box.median) },
            tip: () => ({
              title: axis.title(box.period, false),
              rows: parts(box).map(([label, value]) => ({ key: label, label, value: text(value) })),
              notes: [...(series.length > 1 ? [box.series_label] : []), `${formatValue(box.count, undefined, { locale })} values`],
            }),
          }
        })
        return (
          <MarkPlot
            width={width}
            height={height}
            label={`${props.title}. ${boxes.length} boxes.`}
            marks={marks}
            pickable={false}
          >
            <svg width={width} height={height} aria-hidden="true">
              <Textures id={id} slots={shown.map(([index]) => index)} />
              {y.ticks.map((tick, index) => (
                <g key={tick}>
                  <path
                    d={`M${left} ${Math.round(y.at(tick)) + 0.5}H${width - 14}`}
                    stroke={tick === 0 ? 'var(--chart-axis)' : 'var(--chart-grid)'}
                  />
                  <text className="muted" x={left - 8} y={y.at(tick)} textAnchor="end" dominantBaseline="central">
                    {labels[index]}
                  </text>
                </g>
              ))}
              {drawn.map(({ box, x, top, tall }) => {
                const [center, cap] = [x + thick / 2, thick / 4]
                const color = slotColor(box.series_index)
                return (
                  <g key={`${box.series_index} ${box.period}`} data-box>
                    <path
                      d={
                        `M${center} ${y.at(box.high)}V${top}M${center} ${top + tall}V${y.at(box.low)}` +
                        `M${center - cap} ${y.at(box.high)}h${cap * 2}M${center - cap} ${y.at(box.low)}h${cap * 2}`
                      }
                      stroke={color}
                      strokeWidth="1.5"
                    />
                    <rect x={x} y={top} width={thick} height={tall} rx={Math.min(3, thick / 4)} fill={slotFill(id, box.series_index)} />
                    <path d={`M${x} ${y.at(box.median)}h${thick}`} stroke="var(--color-surface)" strokeWidth="2" />
                    {box.mean >= box.low && box.mean <= box.high && thick >= 6 && (
                      <circle cx={center} cy={y.at(box.mean)} r="3" fill="var(--color-surface)" stroke="var(--color-text)" />
                    )}
                  </g>
                )
              })}
              {axis.ticks(middle, measure).map(({ index, label }) => (
                <text key={index} className="muted" x={middle(index)} y={height - 8} textAnchor="middle">
                  {label}
                </text>
              ))}
            </svg>
          </MarkPlot>
        )
      }}
    </Frame>
  )
}
