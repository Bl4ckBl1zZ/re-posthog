import { queryOptions } from '@tanstack/react-query'

import { type Page, projectPath, request } from '@/api/request'
import type { Author } from '@/features/definitions/api'

import type { Filters } from './criteria'

export interface Cohort {
  id: number
  name: string
  description: string
  /** Members were chosen once. Otherwise the criteria in `filters` find them. */
  is_static: boolean
  filters: Filters
  query: unknown
  deleted: boolean
  created_by: Author | null
  created_at: string
  is_calculating: boolean
  last_calculation: string | null
  errors_calculating: number
  last_error_message: string | null
  /** The last calculation worked, but not as somebody may expect. */
  warning: string | null
  count: number | null
  last_import_total_count: number | null
  last_import_unmatched_count: number | null
}

export interface CohortChange {
  name?: string
  description?: string
  /** Laid over `query` before it is kept. */
  filters_override?: Record<string, unknown>
  is_static?: boolean
  filters?: Filters
  query?: unknown
  /** The text of a CSV file. */
  csv?: string
  /** Uuids of persons for a new static cohort. */
  _create_static_person_ids?: string[]
  deleted?: boolean
}

export interface Member {
  id: string
  name: string
  distinct_ids: string[]
  properties: Record<string, unknown>
  created_at: string
}

export interface Calculation {
  id: number
  finished_at: string
  duration_ms: number
  /** Null if it failed. */
  count: number | null
  error_message: string | null
}

export interface Uses {
  results: { id: number; name: string; short_id: string | null }[]
  total: number
}
export interface Usage {
  feature_flags: Uses
  experiments: Uses
  insights: Uses
  cohorts: Uses
  test_account_filters: Uses
}

/** Asks again while the server calculates. */
const whileCalculating = 2000

export const cohortsQuery = (teamId: number, search = '') =>
  queryOptions({
    queryKey: ['cohorts', teamId, 'list', search],
    queryFn: ({ signal }) =>
      request<Page<Cohort>>('GET', projectPath(teamId, 'cohorts/'), { query: { search, limit: 1000 }, signal }),
    refetchInterval: ({ state }) =>
      state.data?.results.some(({ is_calculating }) => is_calculating) ? 2 * whileCalculating : false,
  })

export const cohortQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: ['cohorts', teamId, 'one', id],
    queryFn: ({ signal }) => request<Cohort>('GET', projectPath(teamId, `cohorts/${id}/`), { signal }),
    refetchInterval: ({ state }) => (state.data?.is_calculating ? whileCalculating : false),
  })

/** Which of these persons are in a static cohort. */
export const amongQuery = (teamId: number, id: number, persons: readonly string[]) =>
  queryOptions({
    queryKey: ['cohorts', teamId, 'among', id, persons],
    queryFn: async ({ signal }) => {
      const query = { person_ids: persons.join(','), limit: persons.length }
      const { results } = await request<Page<Member>>('GET', projectPath(teamId, `cohorts/${id}/persons/`), { query, signal })
      return results.map((member) => member.id)
    },
  })

/** The newest ones. `calculated` makes it load again after a calculation. */
export const historyQuery = (teamId: number, id: number, calculated: string | null, errors: number) =>
  queryOptions({
    queryKey: ['cohorts', teamId, 'history', id, calculated, errors],
    queryFn: ({ signal }) =>
      request<Page<Calculation>>('GET', projectPath(teamId, `cohorts/${id}/calculation_history/`), {
        query: { limit: 10 },
        signal,
      }),
    placeholderData: (before) => before,
  })

export const usageQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: ['cohorts', teamId, 'usage', id],
    queryFn: ({ signal }) => request<Usage>('GET', projectPath(teamId, `cohorts/${id}/used_in/`), { signal }),
  })

export const createCohort = (teamId: number, body: CohortChange) =>
  request<Cohort>('POST', projectPath(teamId, 'cohorts/'), { body })

export const updateCohort = (teamId: number, id: number, body: CohortChange) =>
  request<Cohort>('PATCH', projectPath(teamId, `cohorts/${id}/`), { body })

export const recalculateCohort = (teamId: number, id: number) =>
  request<Cohort>('POST', projectPath(teamId, `cohorts/${id}/recalculate/`))

export const copyAsStatic = (teamId: number, id: number) =>
  request<Cohort>('POST', projectPath(teamId, `cohorts/${id}/duplicate_as_static_cohort/`))

export const addMembers = (teamId: number, id: number, persons: readonly string[]) =>
  request<Cohort>('PATCH', projectPath(teamId, `cohorts/${id}/add_persons_to_static_cohort/`), {
    body: { person_ids: persons },
  })

export const removeMember = (teamId: number, id: number, person: string) =>
  request<Cohort>('PATCH', projectPath(teamId, `cohorts/${id}/remove_person_from_static_cohort/`), {
    body: { person_id: person },
  })
