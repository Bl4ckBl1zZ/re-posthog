import { cell } from './core/csv'
import { formatShare, formatValue } from './core/format'
import { textWidth } from './core/measure'
import { Sparkline } from './Sparkline'
import type { ChartProps, ValueFormat } from './types'
import { Frame } from './ui/Frame'

export interface SingleNumberProps extends ChartProps {
  value: number | null
  /** Value of the comparison period. */
  previous?: number | null
  /** What it is compared with. Default "previous period". */
  previousLabel?: string
  /** Whether growth is good news. Default true. */
  upIsGood?: boolean
  trend?: readonly (number | null)[]
  format?: ValueFormat
  onClick?: () => void
}

export function SingleNumber({
  value,
  previous,
  previousLabel = 'previous period',
  upIsGood = true,
  trend,
  format,
  onClick,
  ...chart
}: SingleNumberProps) {
  const { locale } = chart
  const text = formatValue(value, format, { locale })
  const height = chart.height ?? 140
  return (
    <Frame
      chart={{ ...chart, height }}
      empty={value === null}
      isTable
      table={() => ({
        columns: ['', chart.title],
        rows: [
          [cell('Value'), cell(value, text)],
          ...(previous === undefined
            ? []
            : [[cell(previousLabel), cell(previous, formatValue(previous, format, { locale }))]]),
        ],
      })}
    >
      {(width) => {
        const size = Math.max(16, Math.min(64, height * 0.42, (12 * (width - 4)) / (textWidth(text) * 1.12)))
        const style = { fontSize: size }
        return (
          <div className="chart-number" data-trend={trend ? true : undefined}>
            {onClick ? (
              <button type="button" className="chart-number-value" style={style} onClick={onClick} title="Show persons">
                {text}
              </button>
            ) : (
              <span className="chart-number-value" style={style}>
                {text}
              </span>
            )}
            {previous !== undefined && (
              <Change {...{ value, previous, previousLabel, upIsGood, locale }} before={formatValue(previous, format, { locale })} />
            )}
            {trend && (
              <Sparkline
                title={`${chart.title}, trend`}
                data={trend}
                width={Math.min(width, 240)}
                height={28}
                {...(format ? { format } : {})}
                {...(locale ? { locale } : {})}
              />
            )}
          </div>
        )
      }}
    </Frame>
  )
}

function Change({
  value,
  previous,
  before,
  previousLabel,
  upIsGood,
  locale,
}: {
  value: number | null
  previous: number | null
  before: string
  previousLabel: string
  upIsGood: boolean
  locale: string | undefined
}) {
  const muted = { color: 'var(--color-muted)' }
  if (value === null || previous === null) return <span style={muted}>No {previousLabel} to compare with</span>
  const change = value - previous
  // From 0 there is no percentage. The old value is shown instead.
  const share = previous === 0 ? '' : formatShare(Math.abs(change / previous), locale)
  const word = change > 0 ? 'Up' : change < 0 ? 'Down' : 'No change'
  const good = change === 0 ? undefined : change > 0 === upIsGood
  const color = good === undefined ? 'var(--color-muted)' : good ? 'var(--chart-good)' : 'var(--color-danger)'
  return (
    <span>
      <span style={{ color, fontWeight: 600 }}>
        <span aria-hidden="true">{change > 0 ? '▲ ' : change < 0 ? '▼ ' : ''}</span>
        {`${word} ${change === 0 ? '' : share}`.trim()}
      </span>{' '}
      <span style={muted}>
        from {before}, {previousLabel}
      </span>
    </span>
  )
}
