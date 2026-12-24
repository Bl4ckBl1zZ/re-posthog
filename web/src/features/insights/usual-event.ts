import { queryOptions, useQuery } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'

import type { UsualEvent } from './query'

const has = async (teamId: number, name: string, signal: AbortSignal) => {
  const { results } = await request<Page<{ name: string }>>('GET', projectPath(teamId, 'event_definitions/'), { query: { search: name, limit: 20 }, signal })
  return results.some((event) => event.name === name)
}

const usualEventQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['insights', teamId, 'usual-event'],
    queryFn: async ({ signal }): Promise<UsualEvent> => {
      if (await has(teamId, '$pageview', signal)) return '$pageview'
      return (await has(teamId, '$screen', signal)) ? '$screen' : null
    },
    staleTime: 600_000,
    retry: false,
  })

/** What a new insight counts: visits to pages, else to screens, else every event. `undefined` while nobody knows. */
export function useUsualEvent(teamId: number): UsualEvent | undefined {
  const { data, isError } = useQuery(usualEventQuery(teamId))
  // Only a start, which anybody can change.
  return isError ? '$pageview' : data
}
