import type { BuiltIn, Playlist, Recording } from './api'

export const BUILT_IN_NAMES: Record<BuiltIn, { name: string; description: string }> = {
  history: { name: 'Watch history', description: 'What you have watched, the last one first.' },
  commented: { name: 'Commented recordings', description: 'Those with comments, the newest comment first.' },
  shared: { name: 'Shared recordings', description: 'Those that have a public link.' },
  expiring: { name: 'Expiring recordings', description: 'Those that end soon. Put one into a collection to keep it.' },
}

/** What a page shows first: the first that I have not watched, or the first of all. */
export const firstUnwatched = (rows: readonly Recording[]) => (rows.find(({ viewed }) => !viewed) ?? rows[0])?.id

export interface CollectionFilters {
  search: string
  isPinned: boolean
  /** Id of a user, as text. */
  creator: string | null
  /** Milliseconds. */
  from: number | null
  to: number | null
}

const changed = ({ updated_at, created_at }: Playlist) => Date.parse(updated_at ?? created_at)

export const filterCollections = (all: readonly Playlist[], { search, isPinned, creator, from, to }: CollectionFilters) => {
  const text = search.trim().toLowerCase()
  return all.filter(
    (playlist) =>
      `${playlist.name}\n${playlist.description}`.toLowerCase().includes(text) &&
      (!isPinned || playlist.pinned === true) &&
      (creator === null || String(playlist.created_by) === creator) &&
      (from === null || changed(playlist) >= from) &&
      (to === null || changed(playlist) <= to),
  )
}
