import { useMemo, type ReactNode } from 'react'
import { cell } from './core/csv'
import { formatDuration, formatShare, formatValue } from './core/format'
import { textWidth, truncate } from './core/measure'
import { slotColor } from './core/slots'
import { layoutPaths, type PathLink, type PathNode } from './sankey'
import type { ChartProps, PathsLink } from './types'
import { Frame } from './ui/Frame'
import { MarkPlot, type Mark } from './ui/Plot'

export type PathsPoint =
  | { kind: 'link'; link: PathsLink }
  /** `id` includes the step, as in the result. */
  | ({ kind: 'node' } & PathsNode)

export interface PathsNode {
  id: string
  name: string
  step: number
  value: number
  /** Those of them who went no further. */
  ended: number
  /** Milliseconds from the step before, or null at the first one. */
  average: number | null
}

export interface PathsChartProps extends ChartProps {
  results: readonly PathsLink[]
  /** Addresses are written whole, also when all of them begin with the same. */
  wholeAddresses?: boolean
  onPointClick?: (point: PathsPoint) => void
  /** A button beside a place, such as a menu. */
  nodeSlot?: ((node: PathsNode) => ReactNode) | undefined
}

const measure = (text: string) => textWidth(text)
const NODE = 10
const COLUMN = 170

function ribbon({ source, target, from, to, height }: PathLink): string {
  const a = source.x + NODE
  const b = target.x
  const middle = (a + b) / 2
  return `M${a} ${from}C${middle} ${from} ${middle} ${to} ${b} ${to}V${to + height}C${middle} ${to + height} ${middle} ${from + height} ${a} ${from + height}z`
}

/** What is the same in all addresses, such as `https://example.com`, or nothing. */
export function commonOrigin(results: readonly PathsLink[]): string {
  const origins = new Set<string>()
  for (const { source, target } of results) {
    for (const step of [source, target]) {
      const [, origin] = /^\d+_(https?:\/\/[^/?#]+)/.exec(step) ?? []
      if (origin) origins.add(origin)
    }
  }
  return origins.size === 1 ? [...origins][0]! : ''
}

/** The way people move through steps. Heights are amounts. */
export function PathsChart({ results, wholeAddresses = false, onPointClick, nodeSlot, ...props }: PathsChartProps) {
  const { locale } = props
  const height = props.height ?? 420
  const steps = useMemo(() => new Set(results.flatMap(({ source, target }) => [parseInt(source), parseInt(target)])).size, [results])
  const skipped = useMemo(() => layoutPaths(results, { left: 0, right: 1, top: 0, bottom: 1, gap: 0 }).skipped, [results])
  const count = (value: number) => formatValue(value, undefined, { locale })
  const origin = useMemo(() => (wholeAddresses ? '' : commonOrigin(results)), [results, wholeAddresses])
  /** There is little room, so what all addresses begin with is only in the tooltip and the table. */
  const short = (name: string) => (origin !== '' && name.startsWith(origin) ? name.slice(origin.length) || '/' : name)
  return (
    <Frame
      chart={{ ...props, height }}
      empty={results.length === skipped}
      table={() => ({
        columns: ['From', 'To', 'Count', 'Average time'],
        rows: results.map(({ source, target, value, average_conversion_time: ms }) => [
          cell(source.replace('_', '. ')),
          cell(target.replace('_', '. ')),
          cell(value, count(value)),
          cell(ms, formatDuration(ms / 1000, locale)),
        ]),
      })}
      notes={[skipped > 0 && `${skipped} ${skipped === 1 ? 'path is' : 'paths are'} not drawn; see the table`]}
    >
      {(width, bodyHeight) => {
        const full = Math.max(width, steps * COLUMN)
        const tall = full > width ? bodyHeight - 14 : bodyHeight
        /** For the button beside a name. */
        const side = nodeSlot ? 24 : 0
        const room = full / steps - NODE - 16 - side
        const { nodes, links } = layoutPaths(results, {
          left: 0,
          // The last column's names stand to its right as well.
          right: full - room - NODE - 8 - side,
          top: 4,
          bottom: tall - 4,
          gap: 18,
        })
        const total = nodes.filter(({ step }) => step === nodes[0]!.step).reduce((sum, { value }) => sum + value, 0)
        const marks: Mark[] = []
        const outlines: string[] = []
        const connected: Set<PathLink>[] = []
        const add = (mark: Mark, path: string, related: PathLink[]) => {
          marks.push(mark)
          outlines.push(path)
          connected.push(new Set(related))
        }
        const factOf = ({ id, name, step, value, ended }: PathNode): PathsNode => {
          const before = links.filter(({ target }) => target.id === id)
          const came = before.reduce((sum, link) => sum + link.value, 0)
          const time = before.reduce((sum, link) => sum + link.value * results[link.index]!.average_conversion_time, 0)
          return { id, name, step, value, ended, average: came > 0 ? time / came : null }
        }
        const box = (node: PathNode) => `M${node.x} ${node.y}h${NODE}v${node.height}h${-NODE}z`
        for (const link of links) {
          const { source, target } = link
          add(
            {
              x: source.x + NODE,
              y: Math.min(link.from, link.to) - 2,
              width: target.x - source.x - NODE,
              height: Math.abs(link.from - link.to) + link.height + 4,
              contains: (x, y) => {
                // The same curve as the ribbon.
                const part = (x - source.x - NODE) / (target.x - source.x - NODE)
                const t = solve(part)
                const edge = link.from + (link.to - link.from) * (3 * t * t - 2 * t * t * t)
                return y >= edge - 2 && y <= edge + link.height + 2
              },
              anchor: { x: (source.x + target.x) / 2, y: (link.from + link.to + link.height) / 2 },
              tip: () => ({
                title: `${source.name} → ${target.name}`,
                rows: [
                  { key: 'count', label: 'Count', value: count(link.value) },
                  { key: 'share', label: `Of ${truncate(source.name, 120, measure, true)}`, value: formatShare(link.value / source.value, locale) },
                  {
                    key: 'time',
                    label: 'Average time',
                    value: formatDuration(results[link.index]!.average_conversion_time / 1000, locale),
                  },
                ],
              }),
              pick: () => onPointClick?.({ kind: 'link', link: results[link.index]! }),
            },
            '',
            [link],
          )
        }
        for (const node of nodes) {
          const { name, step, value, ended } = node
          add(
            {
              x: node.x,
              y: node.y - 3,
              width: NODE + 6 + Math.min(room, measure(short(name))),
              height: Math.max(node.height + 6, 16),
              anchor: { x: node.x + NODE, y: node.y + node.height / 2 },
              tip: () => ({
                title: `Step ${step}: ${name}`,
                rows: [
                  { key: 'count', label: 'Count', value: count(value) },
                  { key: 'share', label: 'Of all paths', value: formatShare(value / total, locale) },
                  { key: 'ended', label: 'Went no further', value: count(ended) },
                ],
              }),
              pick: () => onPointClick?.({ kind: 'node', ...factOf(node) }),
            },
            box(node),
            links.filter(({ source, target }) => source === node || target === node),
          )
        }
        const plot = (
          <MarkPlot
            width={full}
            height={tall}
            label={`${props.title}. ${steps} steps, ${nodes.length} places, ${links.length} connections.`}
            marks={marks}
            pickable={!!onPointClick}
            overlay={(index) => (
              <>
                {[...connected[index]!].map((link) => (
                  <path key={link.index} d={ribbon(link)} fill={slotColor(0)} opacity={0.55} />
                ))}
                {outlines[index] && <path d={outlines[index]} fill="none" stroke="var(--color-text)" strokeWidth={1.5} />}
              </>
            )}
          >
            <svg width={full} height={tall} aria-hidden="true">
              {links.map((link) => (
                <path key={link.index} d={ribbon(link)} fill={slotColor(0)} opacity={0.2} />
              ))}
              {nodes.map((node) => {
                const tail = ` ${count(node.value)}`
                return (
                  <g key={node.id}>
                    <path d={box(node)} fill={slotColor(0)} />
                    <text
                      x={node.x + NODE + 5}
                      y={node.y + node.height / 2}
                      dominantBaseline="central"
                      // An edge in the surface colour keeps names readable on ribbons.
                      style={{ paintOrder: 'stroke', stroke: 'var(--color-surface)', strokeWidth: 3 }}
                    >
                      {truncate(short(node.name), room - measure(tail), measure, true)}
                      <tspan className="muted">{tail}</tspan>
                    </text>
                  </g>
                )
              })}
            </svg>
          </MarkPlot>
        )
        if (!nodeSlot) return plot
        return (
          <div className="chart-with-marks" style={{ width: full }}>
            {plot}
            {nodes.map((node) => {
              const tail = ` ${count(node.value)}`
              const name = truncate(short(node.name), room - measure(tail), measure, true)
              return (
                <span key={node.id} className="chart-spot" data-no-export style={{ left: node.x + NODE + 9 + measure(name + tail), top: node.y + node.height / 2 }}>
                  {nodeSlot(factOf(node))}
                </span>
              )
            })}
          </div>
        )
      }}
    </Frame>
  )
}

/** The curve parameter at which the ribbon has covered this part of its width. */
function solve(part: number): number {
  let low = 0
  let high = 1
  for (let i = 0; i < 20; i++) {
    const t = (low + high) / 2
    // Control points at half the width: x = 1.5t(1-t)^2 + 1.5t^2(1-t) + t^3.
    const x = 1.5 * t * (1 - t) ** 2 + 1.5 * t * t * (1 - t) + t ** 3
    if (x < part) low = t
    else high = t
  }
  return (low + high) / 2
}
