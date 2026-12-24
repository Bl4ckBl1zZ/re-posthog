import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { AnswerFilter, SurveyResponse, SurveyStats } from './api'
import { statusOf, type Survey } from './model'

const base: Survey = {
  id: '0190aaaa-0000-7000-8000-000000000001',
  name: 'Net promoter score',
  description: 'For the quarterly report',
  type: 'popover',
  questions: [
    {
      id: 'q1',
      type: 'rating',
      question: 'How likely are you to recommend us?',
      display: 'number',
      scale: 10,
      isNpsQuestion: true,
      lowerBoundLabel: 'Unlikely',
      upperBoundLabel: 'Very likely',
      branching: { type: 'response_based', responseValues: { promoters: 2 } },
    },
    { id: 'q2', type: 'multiple_choice', question: 'What is missing?', choices: ['Speed', 'Price', 'Other'], hasOpenChoice: true },
    { id: 'q3', type: 'open', question: 'Anything else?', optional: true },
  ],
  conditions: { url: '/account', urlMatchType: 'icontains', seenSurveyWaitPeriodInDays: 30 },
  appearance: { thankYouMessageHeader: 'Thank you!', displayThankYouMessage: true },
  translations: null,
  base_language: 'en',
  linked_flag: null,
  linked_flag_id: null,
  targeting_flag: null,
  schedule: 'once',
  iteration_count: null,
  iteration_frequency_days: null,
  repeat_until_stopped: false,
  current_iteration: null,
  enable_partial_responses: true,
  responses_limit: null,
  response_sampling_limit: null,
  response_sampling_interval: null,
  response_sampling_interval_type: null,
  enable_iframe_embedding: false,
  start_date: '2026-12-01T09:00:00Z',
  end_date: null,
  archived: false,
  created_at: '2026-11-30T09:00:00Z',
  created_by: { first_name: 'Ada', email: 'ada@example.com' },
}

const draft: Survey = {
  ...base,
  id: '0190aaaa-0000-7000-8000-000000000002',
  name: 'Checkout feedback',
  description: '',
  questions: [{ id: 'c1', type: 'open', question: 'What stopped you?' }],
  conditions: null,
  start_date: null,
}

const response = (id: number, score: string, choices: string[], text?: string): SurveyResponse => ({
  uuid: `0190bbbb-0000-7000-8000-00000000000${id}`,
  distinct_id: `visitor-${id}`,
  person_id: `0190cccc-0000-7000-8000-00000000000${id}`,
  // Server SDKs send none.
  session_id: id === 1 ? null : `0190dddd-0000-7000-8000-00000000000${id}`,
  submitted_at: `2026-12-0${id}T10:00:00Z`,
  completed: text !== undefined,
  archived: false,
  answers: [
    { question_id: 'q1', question_index: 0, answer: score },
    { question_id: 'q2', question_index: 1, answer: choices },
    ...(text === undefined ? [] : [{ question_id: 'q3', question_index: 2, answer: text }]),
  ],
  extra: { browser: 'Chrome' },
})

const event = (total: number, people = total) => ({ total_count: total, unique_persons: people })
const STATS: SurveyStats = {
  stats: { 'survey shown': event(40, 25), 'survey sent': event(12, 10), 'survey dismissed': event(8, 5) },
  rates: { response_rate: 30, dismissal_rate: 20, unique_users_response_rate: 40, unique_users_dismissal_rate: 20 },
  days: [
    { day: '2026-12-01', shown: 20, sent: 5, dismissed: 3 },
    { day: '2026-12-02', shown: 12, sent: 4, dismissed: 5 },
    { day: '2026-12-04', shown: 8, sent: 3, dismissed: 0 },
  ],
  per_question_stats: [
    {
      question_id: 'q1',
      question_index: 0,
      question_text: 'How likely are you to recommend us?',
      question_type: 'rating',
      response_count: 12,
      distribution: { '10': 5, '9': 2, '8': 3, '4': 2 },
      average: 8.3,
      nps: { promoters: 7, passives: 3, detractors: 2, score: 41.7 },
    },
    {
      question_id: 'q2',
      question_index: 1,
      question_text: 'What is missing?',
      question_type: 'multiple_choice',
      response_count: 9,
      distribution: { Speed: 6, Price: 4, '<other>': 2 },
      average: null,
      nps: null,
    },
    {
      question_id: 'q3',
      question_index: 2,
      question_text: 'Anything else?',
      question_type: 'open',
      response_count: 2,
      distribution: {},
      average: null,
      nps: null,
    },
  ],
}

export const surveys = mockState(() => ({
  // Copies, as tests change them.
  items: structuredClone([base, draft]),
  deleted: [] as Survey[],
  responses: [response(4, '10', ['Speed'], 'Great work'), response(2, '4', ['Price', 'A dark theme'], 'Too slow'), response(1, '9', [])],
}))

export const mock: MockFeature = (world) => {
  const state = surveys(world)
  const find = (id: string | undefined) => {
    const found = state.items.find((item) => item.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const change = (id: string | undefined, edit: Partial<Survey>) => Object.assign(find(id), edit)
  const check = (name: unknown, id?: string) => {
    if (state.items.some((item) => item.name === name && item.id !== id)) {
      throw fail(400, 'unique', 'There is already a survey with this name.', 'name')
    }
  }
  const isWanted = (value: string, wanted: string | null) => wanted === null || wanted === value
  const add = (survey: Partial<Survey>) => {
    const added: Survey = {
      ...draft,
      ...survey,
      id: `0190aaaa-0000-7000-8000-${String(state.items.length + 1).padStart(12, '0')}`,
      start_date: null,
      end_date: null,
    }
    state.items = [added, ...state.items]
    return added
  }
  return {
    'GET /api/projects/:team/surveys/': ({ query }) =>
      page(
        state.items.filter(
          (item) =>
            String(item.archived) === (query.get('archived') ?? 'false') &&
            item.name.toLowerCase().includes((query.get('search') ?? '').toLowerCase()) &&
            isWanted(item.type, query.get('type')) &&
            isWanted(statusOf(item), query.get('status')),
        ),
      ),
    'POST /api/projects/:team/surveys/': ({ body }) => {
      check(body.name)
      return add(body)
    },
    'GET /api/projects/:team/surveys/responses_count/': () => ({ [base.id]: 12 }),
    'GET /api/projects/:team/surveys/:id/': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/surveys/:id/': ({ params, body }) => {
      check(body.name, params.id)
      return change(params.id, body)
    },
    'DELETE /api/projects/:team/surveys/:id/': ({ params }) => {
      state.deleted.push(find(params.id))
      state.items = state.items.filter((item) => item.id !== params.id)
    },
    'POST /api/projects/:team/surveys/:id/restore/': ({ params }) => {
      const back = state.deleted.find((item) => item.id === params.id)
      if (!back) throw fail(404, 'not_found', 'Not found.')
      state.deleted = state.deleted.filter((item) => item !== back)
      state.items = [...state.items, back]
      return back
    },
    'POST /api/projects/:team/surveys/:id/launch/': ({ params }) =>
      change(params.id, { start_date: '2026-12-23T09:00:00Z' }),
    'POST /api/projects/:team/surveys/:id/stop/': ({ params }) => change(params.id, { end_date: '2026-12-23T09:00:00Z' }),
    'POST /api/projects/:team/surveys/:id/duplicate_to_projects/': ({ params, body }) => {
      const source = find(params.id)
      const copy = add({ ...source, name: `${source.name} (copy)` })
      const targets = body.target_team_ids as number[]
      return { created_surveys: targets.map((id) => ({ team_id: id, survey_id: copy.id, name: copy.name })) }
    },
    'GET /api/projects/:team/surveys/:id/stats/': ({ params }) =>
      params.id === base.id
        ? STATS
        : {
            ...STATS,
            stats: { 'survey shown': event(0), 'survey sent': event(0), 'survey dismissed': event(0) },
            days: [],
            per_question_stats: [],
          },
    'GET /api/projects/:team/surveys/:id/responses/': ({ query }) => {
      const question = query.get('question_id')
      // Enough for the tests: "is" with the answer itself.
      const wanted = JSON.parse(query.get('answers') ?? '[]') as AnswerFilter[]
      const fits = ({ answers }: SurveyResponse) =>
        wanted.every(({ question_id: id, operator, value }) => {
          const answer = [answers.find((one) => one.question_id === id)?.answer ?? []].flat()
          return operator !== 'exact' || [value ?? []].flat().some((one) => answer.includes(String(one)))
        })
      const visible = state.responses.filter((item) => (query.get('exclude_archived') !== 'true' || !item.archived) && fits(item))
      const results = visible.flatMap((item) => {
        if (question === null) return [item]
        const answers = item.answers.filter((answer) => answer.question_id === question)
        return answers.length > 0 ? [{ ...item, answers }] : []
      })
      return { results, has_more: false }
    },
    'POST /api/projects/:team/surveys/:id/responses/:response/archive/': ({ params }) => {
      for (const item of state.responses) if (item.uuid === params.response) item.archived = true
      return 200
    },
    'POST /api/projects/:team/surveys/:id/responses/:response/unarchive/': ({ params }) => {
      for (const item of state.responses) if (item.uuid === params.response) item.archived = false
      return 200
    },
  }
}
