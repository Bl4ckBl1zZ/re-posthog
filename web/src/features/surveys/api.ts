import { queryOptions } from '@tanstack/react-query'

import { environmentPath, type Page, projectPath, request } from '@/api/request'

import type { QuestionType, Survey } from './model'

const path = (teamId: number, rest = '') => projectPath(teamId, `surveys/${rest}`)

/** Everything about surveys of a project. Refresh it after a change. */
export const surveysKey = (teamId: number) => ['surveys', teamId]

export const surveysQuery = (teamId: number, search: string, archived: boolean) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'list', { search, archived }],
    queryFn: ({ signal }) =>
      request<Page<Survey>>('GET', path(teamId), { query: { search, archived, limit: 500 }, signal }).then(
        ({ results }) => results,
      ),
  })

/** Answers by survey. */
export const countsQuery = (teamId: number) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'counts'],
    queryFn: ({ signal }) => request<Record<string, number>>('GET', path(teamId, 'responses_count/'), { signal }),
  })

export const surveyQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'one', id],
    queryFn: ({ signal }) => request<Survey>('GET', path(teamId, `${id}/`), { signal }),
  })

type Body = Record<string, unknown>

export const createSurvey = (teamId: number, body: Body) => request<Survey>('POST', path(teamId), { body })
export const updateSurvey = (teamId: number, id: string, body: Body) =>
  request<Survey>('PATCH', path(teamId, `${id}/`), { body })
export const deleteSurvey = (teamId: number, id: string) => request<undefined>('DELETE', path(teamId, `${id}/`))
export const launchSurvey = (teamId: number, id: string) => request<Survey>('POST', path(teamId, `${id}/launch/`))
export const stopSurvey = (teamId: number, id: string) => request<Survey>('POST', path(teamId, `${id}/stop/`))

export interface Copies {
  created_surveys: { team_id: number; survey_id: string; name: string }[]
}

export const copySurvey = (teamId: number, id: string, targets: number[]) =>
  request<Copies>('POST', path(teamId, `${id}/duplicate_to_projects/`), { body: { target_team_ids: targets } })

// --- Results -------------------------------------------------------------------------

export interface EventStats {
  total_count: number
  unique_persons: number
}

export interface QuestionStats {
  question_id: string
  question_index: number
  question_text: string
  question_type: QuestionType
  response_count: number
  distribution: Record<string, number>
  average: number | null
  nps: { promoters: number; passives: number; detractors: number; score: number } | null
}

export interface SurveyStats {
  stats: Record<'survey shown' | 'survey dismissed' | 'survey sent', EventStats>
  rates: { response_rate: number; dismissal_rate: number }
  per_question_stats: QuestionStats[]
  /** Only days with events. */
  days: { day: string; shown: number; dismissed: number; sent: number }[]
}

export interface ResultFilter {
  date_from: string | null
  date_to: string | null
}

export const statsQuery = (teamId: number, id: string, filter: ResultFilter) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'stats', id, filter],
    queryFn: ({ signal }) =>
      request<SurveyStats>('GET', path(teamId, `${id}/stats/`), {
        query: { ...filter, exclude_archived: true, include_per_question_stats: true, include_days: true },
        signal,
      }),
  })

export interface SurveyResponse {
  uuid: string
  distinct_id: string
  submitted_at: string
  completed: boolean
  archived: boolean
  answers: { question_id: string; question_index: number; answer: string | string[] }[]
  extra: Record<string, string | null>
}

export interface ResponsesPage {
  results: SurveyResponse[]
  has_more: boolean
}

interface ResponsesFilter extends ResultFilter {
  question_id?: string
  limit: number
  exclude_archived?: boolean
}

const responsesParams = ({ date_from, date_to, ...rest }: Partial<ResponsesFilter>) => ({
  since: date_from,
  until: date_to,
  ...rest,
})

export const responsesQuery = (teamId: number, id: string, filter: ResponsesFilter) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'responses', id, filter],
    queryFn: ({ signal }) =>
      request<ResponsesPage>('GET', path(teamId, `${id}/responses/`), { query: responsesParams(filter), signal }),
  })

/** The address of a file, which the browser downloads. */
export function exportUrl(teamId: number, id: string, { date_from, date_to }: ResultFilter): string {
  const query = new URLSearchParams({ exclude_archived: 'true' })
  if (date_from) query.set('since', date_from)
  if (date_to) query.set('until', date_to)
  return `${path(teamId, `${id}/responses/export/`)}?${query.toString()}`
}

export const archiveResponse = (teamId: number, id: string, response: string, archive: boolean) =>
  request<unknown>('POST', path(teamId, `${id}/responses/${response}/${archive ? 'archive' : 'unarchive'}/`))

// --- Whether SDKs load surveys -------------------------------------------------------

export const surveysOnQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['surveys-on', teamId],
    queryFn: ({ signal }) =>
      request<{ settings?: Record<string, unknown> }>('GET', environmentPath(teamId), { signal }).then(
        ({ settings }) => settings?.surveys_opt_in === true,
      ),
  })

export const turnSurveysOn = (teamId: number) =>
  request<unknown>('PATCH', environmentPath(teamId), { body: { settings: { surveys_opt_in: true } } })
