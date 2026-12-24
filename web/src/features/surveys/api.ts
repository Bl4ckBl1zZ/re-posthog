import { keepPreviousData, queryOptions } from '@tanstack/react-query'

import { environmentPath, type Page, projectPath, request } from '@/api/request'

import type { PropertyFilter } from '@/components/property-filter'

import type { Appearance, QuestionType, Status, Survey, SurveyType } from './model'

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

export interface ListFilter {
  search: string
  archived: boolean
  type?: SurveyType | undefined
  status?: Status | undefined
  /** `user_id` of a member. */
  created_by?: string | undefined
}

/** The list with all of its filters. */
export const filteredSurveysQuery = (teamId: number, filter: ListFilter) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'list', filter],
    queryFn: async ({ signal }) => {
      const { results } = await request<Page<Survey>>('GET', path(teamId), { query: { ...filter, limit: 500 }, signal })
      return results
    },
    placeholderData: keepPreviousData,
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
/** It comes back as a draft or stopped. */
export const restoreSurvey = (teamId: number, id: string) => request<Survey>('POST', path(teamId, `${id}/restore/`))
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
  rates: {
    response_rate: number
    dismissal_rate: number
    unique_users_response_rate: number
    unique_users_dismissal_rate: number
  }
  per_question_stats: QuestionStats[]
  /** Only days with events. */
  days: { day: string; shown: number; dismissed: number; sent: number }[]
}

/** Such as "the score is at least 9". Of an open or own answer it compares the text. */
export interface AnswerFilter {
  question_id: string
  operator: string
  value?: string | string[] | number
}
/** In a filter, any answer that people typed themselves. */
export const OWN_ANSWER = '<other>'

export interface ResultFilter {
  date_from: string | null
  date_to: string | null
  /** All of them must fit the event with the answers. */
  properties?: readonly PropertyFilter[]
  answers?: readonly AnswerFilter[]
  /** Also the responses that were left out of the results. */
  archived?: boolean
}

/** The server takes both as JSON in the address. */
const chosen = ({ properties = [], answers = [] }: Partial<ResultFilter>) => ({
  ...(properties.length > 0 && { properties: JSON.stringify(properties) }),
  ...(answers.length > 0 && { answers: JSON.stringify(answers) }),
})

export const statsQuery = (teamId: number, id: string, filter: ResultFilter) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'stats', id, filter],
    queryFn: ({ signal }) =>
      request<SurveyStats>('GET', path(teamId, `${id}/stats/`), {
        query: {
          date_from: filter.date_from,
          date_to: filter.date_to,
          ...chosen(filter),
          exclude_archived: filter.archived !== true,
          include_per_question_stats: true,
          include_days: true,
        },
        signal,
      }),
  })

export interface SurveyResponse {
  uuid: string
  distinct_id: string
  person_id: string
  /** Null if the SDK sent none. */
  session_id: string | null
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
  /** The same as `archived`, the other way round. Dashboards use it. */
  exclude_archived?: boolean
}

const responsesParams = ({ date_from, date_to, properties = [], answers = [], archived = false, ...rest }: ResponsesFilter) => ({
  since: date_from,
  until: date_to,
  exclude_archived: !archived,
  ...chosen({ properties, answers }),
  ...rest,
})

export const responsesQuery = (teamId: number, id: string, filter: ResponsesFilter) =>
  queryOptions({
    queryKey: [...surveysKey(teamId), 'responses', id, filter],
    queryFn: ({ signal }) =>
      request<ResponsesPage>('GET', path(teamId, `${id}/responses/`), { query: responsesParams(filter), signal }),
  })

/** The address of a file, which the browser downloads. */
export function exportUrl(teamId: number, id: string, filter: ResultFilter): string {
  const { date_from, date_to, archived = false } = filter
  const query = new URLSearchParams({ exclude_archived: String(!archived), ...chosen(filter) })
  if (date_from) query.set('since', date_from)
  if (date_to) query.set('until', date_to)
  return `${path(teamId, `${id}/responses/export/`)}?${query.toString()}`
}

export const archiveResponse = (teamId: number, id: string, response: string, archive: boolean) =>
  request<unknown>('POST', path(teamId, `${id}/responses/${response}/${archive ? 'archive' : 'unarchive'}/`))

/** The flag that a survey is for, with its variants. */
export const linkedFlagQuery = (teamId: number, id: number) =>
  queryOptions({
    queryKey: ['survey-flag', teamId, id],
    queryFn: ({ signal }) =>
      request<{ id: number; key: string; filters: { multivariate?: { variants?: { key: string }[] } | null } | null }>(
        'GET',
        projectPath(teamId, `feature_flags/${id}/`),
        { signal },
      ),
    staleTime: 60_000,
  })

// --- Settings of the project ----------------------------------------------------------

interface SurveySettings {
  /** Whether SDKs load surveys. */
  isOn: boolean
  /** The look of new surveys, as far as it was set. */
  look: Appearance
  /** All that is stored with it. */
  config: Record<string, unknown>
}

const settingsKey = (teamId: number) => ['survey-settings', teamId]

export const surveySettingsQuery = (teamId: number) =>
  queryOptions({
    queryKey: settingsKey(teamId),
    queryFn: async ({ signal }): Promise<SurveySettings> => {
      const { settings } = await request<{ settings?: Record<string, unknown> }>('GET', environmentPath(teamId), { signal })
      const config = (settings?.survey_config ?? {}) as Record<string, unknown>
      return { isOn: settings?.surveys_opt_in === true, look: (config.appearance ?? {}) as Appearance, config }
    },
  })

export const switchSurveys = (teamId: number, on: boolean) =>
  request<unknown>('PATCH', environmentPath(teamId), { body: { settings: { surveys_opt_in: on } } })

export const saveUsualLook = (teamId: number, config: Record<string, unknown>, appearance: Appearance) =>
  request<unknown>('PATCH', environmentPath(teamId), { body: { settings: { survey_config: { ...config, appearance } } } })
