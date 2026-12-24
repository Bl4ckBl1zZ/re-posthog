import type { Customization, Tile } from './api'
import { inOrder, type Placed } from './layout'

/** Tiles that stand together over the whole width: a group, or those between two groups. */
export interface Band {
  key: string
  /** `null` for tiles without a group. */
  group: string | null
  /** From the top of the band. */
  places: Placed[]
}

/**
 * Below each other in the order of their first tiles, or one tab for each group. `empty` are groups that are shown
 * without a tile too, at the end.
 */
export function bandsOf(places: readonly Placed[], tiles: readonly Pick<Tile, 'id' | 'group_key'>[], tabs = false, empty: readonly string[] = []): Band[] {
  const groups = new Map(tiles.map(({ id, group_key }) => [id, group_key ?? null]))
  const bands: Band[] = []
  let loose = 0
  for (const place of inOrder(places)) {
    const group = groups.get(place.id) ?? null
    const last = bands.at(-1)
    let band = group === null && !tabs ? (last?.group === null ? last : undefined) : bands.find((item) => item.group === group)
    if (!band) {
      band = { key: group === null ? `tiles ${loose++}` : `group ${group}`, group, places: [] }
      bands.push(band)
    }
    band.places.push(place)
  }
  for (const group of empty) if (!bands.some((band) => band.group === group)) bands.push({ key: `group ${group}`, group, places: [] })
  // The first tab is the one that is open, and that is for the groups somebody has made.
  if (tabs) bands.sort((a, b) => Number(a.group === null) - Number(b.group === null))
  return bands.map((band) => {
    if (band.places.length === 0) return band
    const top = Math.min(...band.places.map(({ y }) => y))
    return { ...band, places: band.places.map((place) => ({ ...place, y: place.y - top })) }
  })
}

/** The places on the whole dashboard, one band after the other. */
export function stack(bands: readonly Band[]): Placed[] {
  let top = 0
  return bands.flatMap(({ places }) => {
    const start = top
    top += Math.max(0, ...places.map(({ y, h }) => y + h))
    return places.map((place) => ({ ...place, y: place.y + start }))
  })
}

/** The same bands with one group a place further up or down. Tiles without a group in between count as one place. */
export function moveBand(bands: readonly Band[], key: string, step: -1 | 1): Band[] {
  const at = bands.findIndex((band) => band.key === key)
  const to = at + step
  if (at < 0 || to < 0 || to >= bands.length) return [...bands]
  const next = [...bands]
  const [band] = next.splice(at, 1)
  next.splice(to, 0, band!)
  return next
}

/** What is stored can come from another server, so nothing is taken for granted. */
export function groupOf(customization: Customization | undefined, key: string) {
  const groups = customization?.groups
  const group = groups && Object.hasOwn(groups, key) ? groups[key] : undefined
  return {
    title: typeof group?.title === 'string' && group.title !== '' ? group.title : 'Untitled group',
    collapsed: group?.collapsed === true,
    color: typeof group?.color === 'string' ? group.color : null,
  }
}

export const showsTabs = (customization: Customization | undefined) => customization?.group_display === 'tabs'
