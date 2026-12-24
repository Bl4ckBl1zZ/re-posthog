import { skipToken, useQueries, useQueryClient } from '@tanstack/react-query'

import { type QueryAnswer, type QuerySpec, refreshQuery } from '@/api/query'
import { useTeamId } from '@/app/session'

/** What is known now about queries that other parts of the page run. Asks for nothing by itself. */
export function useAnswers<Results>(specs: readonly QuerySpec[]) {
  const teamId = useTeamId()
  const client = useQueryClient()
  const answers = useQueries({
    queries: specs.map((spec) => ({ queryKey: ['query', teamId, spec] as const, queryFn: skipToken, enabled: false })),
  })
  const running = answers.filter(({ isFetching }) => isFetching).length
  const found = answers.map(({ data }) => data as QueryAnswer<Results> | undefined)
  const times = found.flatMap((answer) => answer?.last_refresh ?? []).toSorted()
  return {
    answers: found,
    running,
    /** The oldest one: everything is at least as new. */
    refreshed: times[0],
    /** All of them again, past what the server has kept. */
    refresh: () => Promise.all(specs.map((spec) => refreshQuery(client, teamId, spec))),
  }
}
