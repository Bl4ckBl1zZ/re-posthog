import { useQuery } from '@tanstack/react-query'

import type { QueryAnswer } from '@/api/query'
import { environmentPath, request } from '@/api/request'
import { liveQuery } from '@/features/replay/api'

/** Someone is there if they sent something in the last five minutes. */
export function useOnline(teamId: number): number | undefined {
  return useQuery({
    queryKey: ['live-users', teamId],
    queryFn: async ({ signal }) => {
      const query = 'SELECT uniq(person_id) FROM events WHERE timestamp > now() - INTERVAL 5 MINUTE AND timestamp <= now()'
      const body = { query: { kind: 'HogQLQuery', query, tags: { productKey: 'web_analytics', name: 'online' } }, refresh: 'force_blocking' }
      const { results } = await request<QueryAnswer<[number][]>>('POST', environmentPath(teamId, 'query/'), { body, signal })
      return results[0]?.[0] ?? 0
    },
    // Only while the tab is in sight, which is the default.
    refetchInterval: 30_000,
    retry: false,
  }).data
}

/**
 * Recordings that got something in the last five minutes. The server counts blocks of the last hour, which it finds by an
 * index, and reads no recording. `undefined` while it is not known, also for those who may not see recordings.
 */
export const useRunningRecordings = (teamId: number): number | undefined => useQuery({ ...liveQuery(teamId), retry: false }).data?.count
