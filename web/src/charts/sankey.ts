import type { PathsLink } from './types'

export interface PathNode {
  id: string
  /** Name without the step number. */
  name: string
  step: number
  value: number
  /** Arrived here and went no further. */
  ended: number
  x: number
  y: number
  height: number
}

export interface PathLink {
  /** Position in the results. */
  index: number
  source: PathNode
  target: PathNode
  value: number
  height: number
  /** Top edge at each end. */
  from: number
  to: number
}

export interface Sankey {
  nodes: PathNode[]
  links: PathLink[]
  steps: number
  /** Results whose names lack a step number or do not go forward. */
  skipped: number
}

const NAME = /^(\d+)_([\s\S]*)$/

export function layoutPaths(
  results: readonly PathsLink[],
  { left, right, top, bottom, gap }: { left: number; right: number; top: number; bottom: number; gap: number },
): Sankey {
  const nodes = new Map<string, PathNode>()
  const links: PathLink[] = []
  const read = (id: string): PathNode | null => {
    const match = NAME.exec(id)
    if (!match) return null
    let node = nodes.get(id)
    if (!node) {
      node = { id, name: match[2]!, step: Number(match[1]), value: 0, ended: 0, x: 0, y: 0, height: 0 }
      nodes.set(id, node)
    }
    return node
  }
  let skipped = 0
  results.forEach(({ source, target, value }, index) => {
    const from = NAME.exec(source)
    const to = NAME.exec(target)
    if (!from || !to || Number(to[1]) <= Number(from[1]) || !(value > 0)) {
      skipped++
      return
    }
    links.push({ index, source: read(source)!, target: read(target)!, value, height: 0, from: 0, to: 0 })
  })
  if (!links.length) return { nodes: [], links, steps: 0, skipped }

  const incoming = new Map<PathNode, PathLink[]>()
  const outgoing = new Map<PathNode, PathLink[]>()
  const add = (map: Map<PathNode, PathLink[]>, node: PathNode, link: PathLink) => {
    const list = map.get(node)
    if (list) list.push(link)
    else map.set(node, [link])
  }
  for (const link of links) {
    add(outgoing, link.source, link)
    add(incoming, link.target, link)
  }
  const sum = (list: PathLink[] = []) => list.reduce((total, { value }) => total + value, 0)
  for (const node of nodes.values()) {
    const [came, left] = [sum(incoming.get(node)), sum(outgoing.get(node))]
    node.value = Math.max(came, left)
    node.ended = Math.max(0, node.value - left)
  }

  const numbers = [...new Set([...nodes.values()].map(({ step }) => step))].sort((a, b) => a - b)
  const columns = numbers.map((step) =>
    [...nodes.values()].filter((node) => node.step === step).sort((a, b) => b.value - a.value),
  )
  // The fullest column decides the scale, so all heights can be compared.
  const most = Math.max(...columns.map(({ length }) => length))
  const space = Math.min(gap, ((bottom - top) * 0.6) / Math.max(1, most - 1))
  const scale = Math.min(
    ...columns.map((column) => (bottom - top - space * (column.length - 1)) / column.reduce((t, { value }) => t + value, 0)),
  )
  const centre = (node: PathNode) => node.y + node.height / 2
  const place = (column: PathNode[]) => {
    let y = top
    for (const node of column) {
      node.y = y
      node.height = Math.max(1, node.value * scale)
      y += node.height + space
    }
  }
  columns.forEach((column, index) => {
    column.forEach((node) => {
      node.x = columns.length > 1 ? left + (index / (columns.length - 1)) * (right - left) : left
    })
    place(column)
  })
  // Ordering each column by where its links come from and go to removes most crossings.
  const sortBy = (column: PathNode[], map: Map<PathNode, PathLink[]>, other: 'source' | 'target') => {
    const position = new Map(
      column.map((node) => {
        const list = map.get(node)
        const total = sum(list)
        return [node, total ? list!.reduce((t, link) => t + centre(link[other]) * link.value, 0) / total : centre(node)]
      }),
    )
    column.sort((a, b) => position.get(a)! - position.get(b)!)
    place(column)
  }
  for (let round = 0; round < 6; round++) {
    columns.slice(1).forEach((column) => sortBy(column, incoming, 'source'))
    if (round < 5) columns.slice(0, -1).reverse().forEach((column) => sortBy(column, outgoing, 'target'))
  }
  for (const node of nodes.values()) {
    let y = node.y
    for (const link of (outgoing.get(node) ?? []).sort((a, b) => a.target.y - b.target.y)) {
      link.height = Math.max(1, link.value * scale)
      link.from = y
      y += link.value * scale
    }
    y = node.y
    for (const link of (incoming.get(node) ?? []).sort((a, b) => a.source.y - b.source.y)) {
      link.to = y
      y += link.value * scale
    }
  }
  return { nodes: columns.flat(), links, steps: columns.length, skipped }
}
