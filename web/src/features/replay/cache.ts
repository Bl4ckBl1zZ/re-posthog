import type { InfiniteData, QueryClient } from '@tanstack/react-query'

import { markViewed, type Recording, type RecordingPage } from './api'

/** Changes recordings in every list that is loaded, so that no list jumps while somebody watches. */
export function patchRecordings(client: QueryClient, teamId: number, ids: readonly string[], change: Partial<Recording>) {
  const patch = (row: Recording): Recording => (ids.includes(row.id) ? { ...row, ...change } : row)
  client.setQueriesData<InfiniteData<RecordingPage>>({ queryKey: ['recordings', teamId, 'list'] }, (data) =>
    data && 'pages' in data
      ? { ...data, pages: data.pages.map((page) => ({ ...page, results: page.results.map(patch) })) }
      : data,
  )
  client.setQueriesData<unknown>({ queryKey: ['playlists', teamId] }, (data: unknown) =>
    Array.isArray(data) && data.every((row: unknown) => typeof row === 'object' && row !== null && 'recording_duration' in row)
      ? (data as Recording[]).map(patch)
      : data,
  )
  for (const id of ids) client.setQueryData<Recording>(['recording', teamId, id], (data) => data && patch(data))
}

/** Notes that I have watched them, or have not. */
export async function mark(client: QueryClient, teamId: number, ids: string[], viewed: boolean) {
  await markViewed(teamId, ids, viewed)
  patchRecordings(client, teamId, ids, { viewed })
}
