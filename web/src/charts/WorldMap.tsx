import { use, useEffect, useMemo, useState } from 'react'
import { totalOf } from './BarChart'
import { cell } from './core/csv'
import { formatShare, formatValue } from './core/format'
import { HEAT_STEPS, quantileBounds } from './core/heat'
import { ChartIcons } from './core/icons'
import { textWidth, truncate } from './core/measure'
import { single } from './series/trends'
import { BREAKDOWN_OTHER, type ChartProps, type TrendPoint, type TrendResult, type ValueFormat } from './types'
import { Frame } from './ui/Frame'
import { PlacesCredit } from './ui/PlacesCredit'
import { MarkPlot, type Mark } from './ui/Plot'

export interface WorldMapProps extends ChartProps {
  /** One result per country, with the ISO 3166-1 alpha-2 code as `breakdown_value`. */
  results: readonly TrendResult[]
  format?: ValueFormat
  onPointClick?: (point: TrendPoint) => void
}

type Outlines = typeof import('./world/countries')

const measure = (text: string) => textWidth(text)

function countryNames(locale = 'en-US'): (code: string) => string {
  const names = new Intl.DisplayNames(locale, { type: 'region', fallback: 'code' })
  return (code) => {
    try {
      return names.of(code) ?? code
    } catch {
      return code
    }
  }
}

export function WorldMap({ results, format, onPointClick, ...props }: WorldMapProps) {
  const { locale } = props
  const iconOf = use(ChartIcons)
  // 17 KB that most pages do not need.
  const [world, setWorld] = useState<Outlines | null>(null)
  const [failed, setFailed] = useState(false)
  useEffect(() => {
    let active = true
    import('./world/countries').then(
      (loaded) => active && setWorld(loaded),
      () => active && setFailed(true),
    )
    return () => {
      active = false
    }
  }, [])
  const name = useMemo(() => countryNames(locale), [locale])
  const rows = useMemo(
    () =>
      results
        .map((result, index) => ({ index, result, code: String(single(result.breakdown_value)).toUpperCase(), value: totalOf(result) }))
        .filter(({ result }) => result.compare_label !== 'previous')
        .sort((a, b) => (b.value ?? 0) - (a.value ?? 0)),
    [results],
  )
  const total = rows.reduce((sum, { value }) => sum + (value ?? 0), 0)
  const text = (value: number | null) => formatValue(value, format, { locale })
  const label = (code: string) =>
    /^[A-Z]{2}$/.test(code) ? name(code) : code === BREAKDOWN_OTHER.toUpperCase() ? 'Other' : 'Unknown'
  const bounds = useMemo(() => quantileBounds(rows.map(({ value }) => value ?? 0)), [rows])
  const known = useMemo(() => new Set(world?.COUNTRIES.map(([code]) => code)), [world])
  const missing = world ? rows.filter(({ code }) => !known.has(code)) : []

  return (
    <Frame
      chart={props}
      empty={!rows.length}
      credit={<PlacesCredit />}
      table={() => ({
        columns: ['Country', 'Code', 'Value', 'Share'],
        rows: rows.map(({ code, value }) => [
          cell(label(code)),
          cell(/^[A-Z]{2}$/.test(code) ? code : null),
          cell(value, text(value)),
          cell(value !== null && total ? value / total : null, total ? formatShare((value ?? 0) / total, locale) : '–'),
        ]),
      })}
      notes={[
        failed && 'The map could not be loaded; the table has the values',
        missing.length > 0 &&
          `Not on the map: ${missing
            .slice(0, 3)
            .map(({ code, value }) => `${label(code)} ${text(value)}`)
            .join(', ')}${missing.length > 3 ? ` and ${missing.length - 3} more` : ''}`,
      ]}
    >
      {(width, height) => {
        if (!world) return <div className="chart-empty">{failed ? 'No map' : 'Loading…'}</div>
        // The five largest are written out, so the map can be read without its colours.
        const side = width >= 560 ? 190 : 0
        const room = width - side
        const scale = Math.min(room / world.WORLD_WIDTH, (height - 26) / world.WORLD_HEIGHT)
        const left = (room - world.WORLD_WIDTH * scale) / 2
        const top = (height - 26 - world.WORLD_HEIGHT * scale) / 2
        const byCode = new Map(rows.map((row) => [row.code, row]))
        const step = (value: number | null | undefined) => {
          if (!value || value < 0) return 0
          const found = bounds.findIndex((bound) => value <= bound)
          // With fewer groups than colours, use the far ends of the ramp.
          return bounds.length === 1 ? 4 : 1 + Math.round((found / (bounds.length - 1)) * (HEAT_STEPS - 1))
        }
        const fill = (value: number | null | undefined) => {
          const at = step(value)
          return at ? `var(--chart-heat-${at})` : 'var(--chart-empty)'
        }
        const paths = new Map<string, Path2D>()
        const context = document.createElement('canvas').getContext('2d')
        const inside = (outline: string, x: number, y: number) => {
          if (!context) return false
          let path = paths.get(outline)
          if (!path) paths.set(outline, (path = new Path2D(outline)))
          return context.isPointInPath(path, ((x - left) / scale) * 2, ((y - top) / scale) * 2)
        }
        const marks: Mark[] = rows.flatMap((row) => {
          const country = world.COUNTRIES.find(([code]) => code === row.code)
          if (!country) return []
          const [code, cx, cy, outline] = country
          const x = left + cx * scale
          const y = top + cy * scale
          const small = { x: x - 10, y: y - 10, width: 20, height: 20 }
          return [
            {
              ...(outline ? { x: 0, y: 0, width: room, height } : small),
              ...(outline ? { contains: (px: number, py: number) => inside(outline, px, py) } : {}),
              anchor: { x, y },
              tip: () => ({
                title: label(code),
                icon: iconOf?.(code),
                rows: [
                  { key: 'value', label: 'Value', value: text(row.value) },
                  { key: 'share', label: 'Share', value: formatShare(total ? (row.value ?? 0) / total : 0, locale) },
                ],
              }),
              pick: () =>
                onPointClick?.({ result: row.result, resultIndex: row.index, index: null, day: null, value: row.value }),
            },
          ]
        })
        const markCodes = rows.filter(({ code }) => known.has(code)).map(({ code }) => code)
        const view = `translate(${left} ${top}) scale(${scale})`
        const compact = (value: number) => formatValue(value, format, { locale, compact: Math.abs(value) >= 10_000 })
        return (
          <MarkPlot
            width={width}
            height={height}
            label={`${props.title}. ${rows.length} countries. Highest: ${rows
              .slice(0, 3)
              .map(({ code, value }) => `${label(code)} ${text(value)}`)
              .join(', ')}.`}
            marks={marks}
            pickable={!!onPointClick}
            overlay={(index) => {
              const [, cx, cy, outline] = world.COUNTRIES.find(([code]) => code === markCodes[index])!
              const line = { fill: 'none', stroke: 'var(--color-text)', strokeWidth: 1.5, vectorEffect: 'non-scaling-stroke' } as const
              return (
                <g transform={view}>
                  {outline ? (
                    <path d={outline} transform="scale(0.5)" {...line} />
                  ) : (
                    <circle cx={cx} cy={cy} r={6 / scale} {...line} />
                  )}
                </g>
              )
            }}
          >
            <svg width={width} height={height} aria-hidden="true">
              <g transform={view} stroke="var(--color-surface)" strokeWidth={0.6 / scale}>
                <g transform="scale(0.5)" strokeWidth={1.2 / scale}>
                  {world.UNCLAIMED.map((outline, index) => (
                    <path key={index} d={outline} fill="var(--chart-empty)" />
                  ))}
                  {world.COUNTRIES.map(
                    ([code, , , outline]) =>
                      outline && <path key={code} d={outline} fill={fill(byCode.get(code)?.value)} />,
                  )}
                </g>
                {world.COUNTRIES.map(
                  ([code, cx, cy, outline]) =>
                    !outline &&
                    step(byCode.get(code)?.value) > 0 && (
                      <circle key={code} cx={cx} cy={cy} r={4 / scale} fill={fill(byCode.get(code)?.value)} />
                    ),
                )}
              </g>
              {bounds.map((bound, index) => {
                const cellWidth = Math.min(84, (room - 16) / bounds.length)
                const from = index === 0 ? 0 : bounds[index - 1]!
                const x = 8 + index * cellWidth
                return (
                  <g key={bound}>
                    <rect x={x} y={height - 24} width={cellWidth - 2} height={8} rx={2} fill={fill(bound)} />
                    <text className="muted" x={x} y={height - 4} style={{ fontSize: 11 }}>
                      {truncate(`${index === 0 ? '≤' : '>'} ${compact(index === 0 ? bound : from)}`, cellWidth - 4, measure)}
                    </text>
                  </g>
                )
              })}
              {side > 0 &&
                rows.slice(0, 5).map(({ code, value }, index) => {
                  const shown = text(value)
                  const y = height / 2 - 48 + index * 24
                  return (
                    <g key={index}>
                      <text x={room + 12} y={y}>
                        {truncate(label(code), side - 24 - measure(shown), measure)}
                      </text>
                      <text className="muted" x={width - 4} y={y} textAnchor="end">
                        {shown}
                      </text>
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
