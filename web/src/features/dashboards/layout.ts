import type { Box, Compaction, Customization, Spacing, Tile } from './api'

export const COLUMNS = 12
export const ROW_HEIGHT = 80
export const GAP = 16
/** Between two tiles, in pixels, by PostHog's names. */
export const GAPS: Record<Spacing, number> = { tight: 8, condensed: 12, standard: 16, relaxed: 32, wide: 48 }
export const spacingOf = (customization: Customization | undefined): Spacing => {
  const name = customization?.tile_spacing
  return name !== undefined && Object.hasOwn(GAPS, name) ? (name as Spacing) : 'standard'
}
export const compactionOf = (customization: Customization | undefined): Compaction => {
  const name = customization?.layout_compaction
  return name === 'horizontal' || name === 'stable' ? name : 'vertical'
}
const DEFAULT = { w: 6, h: 5 }

export interface Placed extends Box {
  id: number
}

const overlap = (a: Box, b: Box) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
const whole = (value: unknown, min: number, max: number, fallback: number) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.min(max, Math.max(min, Math.round(value))) : fallback

/** A stored place that fits into the grid, whatever has been saved. */
function clean(box: Partial<Box>): Box {
  const w = whole(box.w, 1, COLUMNS, DEFAULT.w)
  return {
    w,
    h: whole(box.h, 1, 50, DEFAULT.h),
    x: whole(box.x, 0, COLUMNS - w, 0),
    y: whole(box.y, 0, 100_000, 0),
  }
}

/** Where each tile stands. Those without a place go below the others, two in a row. */
export function placeTiles(tiles: readonly Pick<Tile, 'id' | 'layouts' | 'text' | 'button_tile'>[]): Placed[] {
  const placed = tiles.filter(({ layouts }) => layouts.sm).map(({ id, layouts }) => ({ id, ...clean(layouts.sm ?? {}) }))
  const end = Math.max(0, ...placed.map(({ y, h }) => y + h))
  for (const { id, layouts, text, button_tile } of tiles) {
    if (layouts.sm) continue
    const size = text ? { w: COLUMNS, h: 1 } : button_tile ? { w: DEFAULT.w, h: 1 } : DEFAULT
    let box = { id, x: 0, y: end, ...size }
    while (placed.some((other) => overlap(box, other))) {
      box = box.x + box.w * 2 <= COLUMNS ? { ...box, x: box.x + box.w } : { ...box, x: 0, y: box.y + 1 }
    }
    placed.push(box)
  }
  return placed
}

/** From the top left to the bottom right, as they are read. */
export const inOrder = (boxes: readonly Placed[]) => boxes.toSorted((a, b) => a.y - b.y || a.x - b.x || a.id - b.id)

export const heightOf = (rows: number, gap = GAP) => rows * ROW_HEIGHT + (rows - 1) * gap

const isSameBox = (a: Box, b: Box) => a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h

/** Those of `after` that do not stand where they stood in `before`. */
export function changedPlaces(before: readonly Placed[], after: readonly Placed[]): Placed[] {
  const known = new Map(before.map((place) => [place.id, place]))
  return after.filter((place) => {
    const old = known.get(place.id)
    return !old || !isSameBox(old, place)
  })
}

/** Tiles go up until they touch another one or the top, as they do while somebody drags. */
export function closeGaps(boxes: readonly Placed[]): Placed[] {
  const done: Placed[] = []
  for (const box of inOrder(boxes)) {
    let next = box
    while (next.y > 0 && !done.some((other) => overlap(other, { ...next, y: next.y - 1 }))) next = { ...next, y: next.y - 1 }
    done.push(next)
  }
  return done
}

/** For those who cannot drag: makes one tile larger or smaller, or swaps it with its neighbour. */
export function nudge(boxes: readonly Placed[], id: number, change: 'earlier' | 'later' | Partial<Pick<Box, 'w' | 'h'>>): Placed[] {
  const sorted = inOrder(boxes)
  const index = sorted.findIndex((box) => box.id === id)
  const box = sorted[index]
  if (!box) return [...boxes]
  if (typeof change !== 'string') {
    const next = { ...box, ...clean({ ...box, ...change }) }
    return pushDown(sorted.with(index, next), next)
  }
  const other = sorted[change === 'earlier' ? index - 1 : index + 1]
  if (!other) return sorted
  const [first, second] = change === 'earlier' ? [box, other] : [other, box]
  // They change places. The size stays, so what is covered then goes down.
  const to = (item: Placed, { x, y }: Placed) => ({ ...item, x: Math.min(x, COLUMNS - item.w), y })
  const moved = sorted.map((item) => (item === first ? to(first, second) : item === second ? to(second, first) : item))
  return pushDown(moved, to(first, second))
}

/** Tiles that are covered go down, as when dragging. */
function pushDown(boxes: readonly Placed[], fixed: Placed): Placed[] {
  const done = [fixed]
  for (const box of inOrder(boxes.filter(({ id }) => id !== fixed.id))) {
    let next = box
    for (let hit = done.find((item) => overlap(item, next)); hit; hit = done.find((item) => overlap(item, next))) {
      next = { ...next, y: hit.y + hit.h }
    }
    done.push(next)
  }
  return done
}
