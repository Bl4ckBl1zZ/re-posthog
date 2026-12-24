import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'

/** A thing by its kind and what stands for it in its address, such as `insight` and `aBc123`. */
export interface Thing {
  type: string
  ref: string
}

export interface StarredItem extends Thing {
  id: number
  name: string
  /** Below the project. */
  href: string
}

export interface RecentItem extends Thing {
  name: string
  href: string
  viewed_at: string
}

const starredKey = (teamId: number) => ['starred', teamId] as const

/** What this person has starred here, in their own order. Things that are deleted are left out. */
export const starredQuery = (teamId: number) =>
  queryOptions({
    queryKey: starredKey(teamId),
    queryFn: ({ signal }) =>
      request<{ results: StarredItem[] }>('GET', projectPath(teamId, 'starred/'), { signal }).then(({ results }) => results),
    staleTime: 60_000,
  })

export const addStar = (teamId: number, item: Omit<StarredItem, 'id'>) =>
  request<StarredItem>('POST', projectPath(teamId, 'starred/'), { body: item })
export const removeStar = (teamId: number, id: number) => request<void>('DELETE', projectPath(teamId, `starred/${id}/`))
/** All ids in their new order. */
export const orderStars = (teamId: number, ids: number[]) =>
  request<void>('PATCH', projectPath(teamId, 'starred/'), { body: { order: ids } })

/** What this person has opened last, the newest first. */
export const recentQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['recent', teamId],
    queryFn: ({ signal }) =>
      request<{ results: RecentItem[] }>('GET', projectPath(teamId, 'recent/'), { signal }).then(({ results }) => results),
    staleTime: 60_000,
  })

export const addRecent = (teamId: number, item: Omit<RecentItem, 'viewed_at'>) =>
  request<void>('POST', projectPath(teamId, 'recent/'), { body: item })

// --- Folders -------------------------------------------------------------------------

/** Everybody in the project sees the same folders. */
export interface FolderEntry extends Thing {
  /** Of the shortcut, when it is one. */
  shortcut: number | null
  name: string
  folder: string
  created_by: number | null
  created_at: string
}

export interface FolderFilter {
  /** Only what lies directly in it. Without it, everything. */
  folder?: string | undefined
  search?: string | undefined
  type?: string | undefined
  mine?: boolean | undefined
  sort?: 'name' | 'newest' | undefined
}

const foldersKey = (teamId: number) => ['folders', teamId] as const

/** The paths of all folders, such as `Growth/Launch`. */
export const foldersQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...foldersKey(teamId), 'all'],
    queryFn: ({ signal }) =>
      request<{ results: string[] }>('GET', projectPath(teamId, 'folders/'), { signal }).then(({ results }) => results),
    staleTime: 30_000,
  })

export const entriesQuery = (teamId: number, filter: FolderFilter) =>
  queryOptions({
    queryKey: [...foldersKey(teamId), 'entries', filter],
    queryFn: ({ signal }) => {
      // An empty value would not be sent, and would mean everything. This is the outermost place.
      const query = { ...filter, folder: filter.folder === '' ? '/' : filter.folder }
      return request<Page<FolderEntry> & { more: boolean }>('GET', projectPath(teamId, 'folders/entries/'), { query, signal })
    },
    staleTime: 10_000,
  })

/** The folder of one thing. */
export const folderOfQuery = (teamId: number, { type, ref }: Thing) =>
  queryOptions({
    queryKey: [...foldersKey(teamId), 'of', type, ref],
    queryFn: ({ signal }) => request<{ folder: string }>('GET', projectPath(teamId, 'folders/of/'), { query: { type, ref }, signal }),
  })

export const createFolder = (teamId: number, path: string) =>
  request<{ path: string }>('POST', projectPath(teamId, 'folders/'), { body: { path } })
/** With all that is in it. */
export const renameFolder = (teamId: number, path: string, to: string) =>
  request<{ path: string }>('PATCH', projectPath(teamId, 'folders/'), { body: { path, to } })

export interface Moved extends Thing {
  /** The folder before. */
  from: string
}
/** All that is needed to bring a folder back. */
export interface Deleted {
  folders: string[]
  moved: Moved[]
  shortcuts: (Thing & { folder: string })[]
}
/** What was in it goes to the folder around it. */
export const deleteFolder = (teamId: number, path: string) =>
  request<Deleted>('POST', projectPath(teamId, 'folders/delete/'), { body: { path } })

export const moveThings = (teamId: number, items: Thing[], folder: string) =>
  request<{ moved: Moved[] }>('POST', projectPath(teamId, 'folders/move/'), {
    body: { items: items.map(({ type, ref }) => ({ type, ref })), folder },
  })

/** The same thing in a second folder. */
export const addShortcut = (teamId: number, { type, ref }: Thing, folder: string) =>
  request<{ id: number }>('POST', projectPath(teamId, 'folders/shortcuts/'), { body: { type, ref, folder } })
export const deleteShortcut = (teamId: number, id: number) =>
  request<void>('DELETE', projectPath(teamId, `folders/shortcuts/${id}/`))

/** Back to where each of them was. */
export async function moveBack(teamId: number, moved: Moved[]) {
  const places = new Map<string, Thing[]>()
  for (const { from, type, ref } of moved) places.set(from, [...(places.get(from) ?? []), { type, ref }])
  for (const [folder, items] of places) await moveThings(teamId, items, folder)
}

/** The folder again, with all that was in it. */
export async function bringBack(teamId: number, { folders, moved, shortcuts }: Deleted) {
  // One by one: each needs those above it, which come first.
  for (const path of folders.toSorted()) await createFolder(teamId, path)
  await moveBack(teamId, moved)
  for (const { folder, ...thing } of shortcuts) await addShortcut(teamId, thing, folder)
}

// --- Invites to this person ----------------------------------------------------------

/** To an organisation that this person is not in yet. */
export interface OwnInvite {
  id: string
  organization_id: string
  organization_name: string
  invited_by: string | null
  created_at: string
}

// --- Search --------------------------------------------------------------------------

export interface SearchHit {
  type: string
  result_id: string
  extra_fields: { name?: string | null; key?: string }
  rank: number
}

export interface SearchFilter {
  q: string
  not_q?: string | undefined
  /** Kinds, with commas. */
  entities?: string | undefined
  not_entities?: string | undefined
  /** `me`, or a part of the name or address. */
  created_by?: string | undefined
  not_created_by?: string | undefined
  folder?: string | undefined
  not_folder?: string | undefined
  name?: string | undefined
  not_name?: string | undefined
  /** Hits of each kind. */
  limit?: number | undefined
}

export const searchAllQuery = (teamId: number, filter: SearchFilter) =>
  queryOptions({
    queryKey: ['search', teamId, filter],
    queryFn: ({ signal }) =>
      request<{ results: SearchHit[]; counts: Record<string, number> }>('GET', projectPath(teamId, 'search/'), {
        query: { ...filter },
        signal,
      }),
    staleTime: 30_000,
  })
