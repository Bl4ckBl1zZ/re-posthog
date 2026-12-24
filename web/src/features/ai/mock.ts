import { fail, type MockFeature } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { ArchivedPrompt, ErrorUse, EventDetail, EventRow, Overview, Preview, Prompt, PromptDetail, Session, ToolStep, ToolUse, Trace, TraceEvent, UserUse } from './api'

const DAYS = ['2026-12-16', '2026-12-17', '2026-12-18', '2026-12-20', '2026-12-21', '2026-12-22']

const overview: Overview = {
  totals: {
    traces: 210,
    generations: 640,
    errors: 12,
    users: 48,
    cost: 18.42,
    input_tokens: 2_410_000,
    output_tokens: 312_000,
    latency_avg: 1.9,
    latency_p95: 6.4,
    without_cost: 3,
  },
  days: DAYS.map((day, index) => ({
    day,
    generations: 80 + index * 9,
    errors: index % 3,
    cost: 2 + index * 0.4,
    input_tokens: 300_000 + index * 40_000,
    output_tokens: 40_000 + index * 5_000,
    latency_p95: 5 + (index % 4),
  })),
  models: [
    { model: 'claude-sonnet-5', provider: 'anthropic', generations: 410, errors: 9, cost: 16.1, input_tokens: 1_900_000, output_tokens: 280_000, latency_avg: 2.3, latency_p95: 7.1 },
    { model: 'gpt-4o-mini', provider: 'openai', generations: 230, errors: 3, cost: 2.32, input_tokens: 510_000, output_tokens: 32_000, latency_avg: 0.8, latency_p95: 1.7 },
  ],
}

const SEEN = { first_seen: '2026-12-16T09:00:00Z', last_seen: '2026-12-22T12:00:00Z' }
const users: UserUse[] = [
  { distinct_id: 'user-7', traces: 31, generations: 90, errors: 1, cost: 4.2, ...SEEN },
  { distinct_id: 'user-12', traces: 12, generations: 33, errors: 0, cost: 0.0042, ...SEEN },
]
const errors: ErrorUse[] = [
  { message: 'Rate limit of <N> requests reached', count: 9, traces: 7, generations: 9, spans: 0, embeddings: 0, sessions: 5, users: 4, days: 3, trace_id: 'trace-2', ...SEEN },
  { message: 'Timeout: no answer from the shop', count: 2, traces: 2, generations: 0, spans: 2, embeddings: 0, sessions: 1, users: 1, days: 1, trace_id: 'trace-1', ...SEEN },
]
const tools: ToolUse[] = [
  { tool: 'search_orders', calls: 120, results: 110, failures: 11, traces: 88, users: 30, sessions: 61, alone: 0.75, days: 6, ...SEEN },
  { tool: 'send_mail', calls: 14, results: 0, failures: 0, traces: 14, users: 9, sessions: 12, alone: 0, days: 4, ...SEEN },
]

const toolSteps: ToolStep[] = [
  { before: null, after: 'search_orders', count: 80, traces: 80 },
  { before: 'search_orders', after: 'send_mail', count: 14, traces: 14 },
  { before: 'send_mail', after: null, count: 14, traces: 14 },
  { before: 'search_orders', after: null, count: 66, traces: 66 },
  { before: null, after: 'read_page', count: 9, traces: 5 },
]

const sessions: Session[] = [
  { id: 'chat-1', name: 'Answer a question', latency: 5.1, distinct_id: 'user-7', traces: 2, generations: 4, errors: 1, cost: 0.41, started_at: '2026-12-22T11:00:00Z', last_seen: '2026-12-22T12:00:00Z' },
  { id: 'chat-2', name: '', latency: 0.4, distinct_id: 'user-12', traces: 1, generations: 1, errors: 0, cost: 0.002, started_at: '2026-12-22T10:00:00Z', last_seen: '2026-12-22T10:00:00Z' },
]

const trace = (id: string, name: string, more: Partial<Trace> = {}): Trace => ({
  id,
  name,
  session_id: 'chat-1',
  distinct_id: 'user-7',
  started_at: '2026-12-22T12:00:00.000000Z',
  events: 4,
  generations: 2,
  errors: 0,
  models: ['claude-sonnet-5'],
  tools: ['search_orders'],
  cost: 0.0123,
  input_tokens: 1840,
  output_tokens: 212,
  latency: 3.4,
  ...more,
})

const step = (n: number, event: string, name: string, span: string, parent: string, more: Partial<TraceEvent> = {}): TraceEvent => ({
  uuid: `0195dddd-0000-7000-8000-${String(n).padStart(12, '0')}`,
  event,
  timestamp: `2026-12-22T12:00:0${n}.000000Z`,
  started_at: `2026-12-22T12:00:0${n - 1}.000000Z`,
  span_id: span,
  parent_id: parent,
  name,
  distinct_id: 'user-7',
  model: '',
  provider: '',
  cost: null,
  input_tokens: null,
  output_tokens: null,
  latency: 1,
  is_error: false,
  error: '',
  ...more,
})

const model = { model: 'claude-sonnet-5', provider: 'anthropic', cost: 0.006, input_tokens: 920, output_tokens: 106 }
const steps = [
  step(1, '$ai_trace', 'Answer a question', 'root', '', { latency: 3.4 }),
  step(2, '$ai_span', 'agent', 'agent', 'root', { latency: 3.3 }),
  step(3, '$ai_generation', '', 'first', 'agent', model),
  step(4, '$ai_span', 'search_orders', 'tool', 'agent', { latency: 0.2, is_error: true, error: 'Timeout: no answer from the shop' }),
  step(5, '$ai_generation', '', 'second', 'agent', model),
]

const said: Record<string, Record<string, unknown>> = {
  '3': {
    $ai_input: [
      { role: 'system', content: 'You help customers of a lamp shop.' },
      { role: 'user', content: [{ type: 'text', text: 'Where is my order?' }] },
    ],
    $ai_output_choices: [
      { role: 'assistant', content: [{ type: 'tool_use', name: 'search_orders', input: { customer: 'user-7' } }] },
    ],
    $ai_model: 'claude-sonnet-5',
  },
  '4': { $ai_input_state: { customer: 'user-7' } },
  '5': {
    $ai_input: [
      { role: 'system', content: 'You help customers of a lamp shop.' },
      { role: 'user', content: [{ type: 'text', text: 'Where is my order?' }] },
    ],
    $ai_output_choices: [{ role: 'assistant', content: 'It arrives tomorrow.' }],
  },
}

const prompt = (version: number, latest: number, text: string): Prompt => ({
  id: `prompt-${version}`,
  name: 'support-agent',
  prompt: text,
  config: null,
  prompt_preview: text.slice(0, 160),
  version,
  latest_version: latest,
  version_count: latest,
  is_latest: version === latest,
  version_description: version === 2 ? 'Shorter answers' : null,
  labels: version === 1 ? ['production'] : [],
  all_labels: [{ name: 'production', version: 1 }],
  created_by: { id: 1, first_name: 'Ada', email: 'ada@example.com' },
  created_at: '2026-12-20T10:00:00Z',
})

/** Newest first. */
export const prompts = mockState(() => ({
  versions: [prompt(2, 2, 'Help {{name}}. Be brief.'), prompt(1, 2, 'Help {{name}}.')],
  others: [] as Prompt[],
  archived: [] as (ArchivedPrompt & { versions: Prompt[] })[],
}))

export const mock: MockFeature = (world) => {
  const state = prompts(world)
  const labels = () => state.versions.flatMap(({ labels: own, version }) => own.map((name) => ({ name, version })))
  const drop = (label: string) => {
    for (const version of state.versions) version.labels = version.labels.filter((own) => own !== label)
  }
  /** One page with all, in the order that was asked for. */
  const page = <Row extends object>(rows: Row[], query: URLSearchParams) => {
    const column = (query.get('sort') ?? '') as keyof Row
    const by = query.get('ascending') === 'true' ? 1 : -1
    const results = rows.toSorted((a, b) => (a[column] === b[column] ? 0 : a[column] > b[column] ? by : -by))
    return { results, has_more: false }
  }
  const allVersions = (name: string) => (name === 'support-agent' ? state.versions : state.others.filter((one) => one.name === name))
  return {
    'GET /api/projects/:team/ai/overview/': () => overview,
    'GET /api/projects/:team/ai/users/': ({ query }) => page(users, query),
    'GET /api/projects/:team/ai/errors/': ({ query }) => page(errors, query),
    'GET /api/projects/:team/ai/tools/order/': ({ query }) => {
      const tool = query.get('tool')
      return page(toolSteps.filter(({ before, after }) => tool === null || before === tool || after === tool), query)
    },
    'GET /api/projects/:team/ai/tools/': ({ query }) => page(tools, query),
    'GET /api/projects/:team/ai/previews/': ({ query }) => {
      const ids = JSON.parse(query.get('traces') ?? query.get('events') ?? '[]') as string[]
      return {
        results: ids.map((id): Preview => (id === 'trace-2' ? { id, input: 'Summarise: a very good lamp', output: '' } : { id, input: 'Where is my order?', output: 'It arrives tomorrow.' })),
      }
    },
    'GET /api/projects/:team/ai/traces/': ({ query }) => {
      const all = [
        trace('trace-1', 'Answer a question'),
        trace('trace-2', 'Summarise a review', { errors: 1, cost: 0.4, models: ['gpt-4o-mini'], distinct_id: 'user-12' }),
      ]
      const search = (query.get('search') ?? '').toLowerCase()
      const results = all.filter(
        ({ name, id, session_id, errors, distinct_id }) =>
          (query.get('session') === null || query.get('session') === session_id) &&
          (search === '' || name.toLowerCase().includes(search) || id === search || session_id === search) &&
          (query.get('errors') !== 'true' || errors > 0) &&
          (query.get('error') === null || errors > 0) &&
          (query.get('user') === null || query.get('user') === distinct_id),
      )
      return { results, has_more: false }
    },
    'GET /api/projects/:team/ai/traces/:id/': ({ params }) => {
      if (params.id === 'trace-2') {
        const only = step(3, '$ai_generation', '', 'only', '', { model: 'gpt-4o-mini', provider: 'openai', is_error: true, error: 'Rate limit of 60 requests reached' })
        return { trace: trace('trace-2', 'Summarise a review', { errors: 1, distinct_id: 'user-12' }), events: [only], is_cut: false }
      }
      if (params.id !== 'trace-1') throw fail(404, 'not_found', 'Not found.')
      return { trace: trace('trace-1', 'Answer a question'), events: steps, is_cut: false }
    },
    'GET /api/projects/:team/ai/events/': ({ query }) => {
      const event = query.get('event') ?? '$ai_generation'
      const row: EventRow = { ...step(3, event, '', '', '', model), trace_id: 'trace-1', tools: ['search_orders'], text: '' }
      const failed: EventRow = { ...row, uuid: '0195dddd-0000-7000-8000-000000000099', model: 'gpt-4o-mini', provider: 'openai', trace_id: 'trace-2', tools: [], is_error: true, error: 'Rate limit of 60 requests reached' }
      if (event === '$ai_feedback') return { results: [{ ...row, text: 'That helped me' }], has_more: false }
      if (event === '$ai_metric') return { results: [], has_more: false }
      const tool = query.get('tool')
      const only = (one: EventRow) => (query.get('errors') !== 'true' || one.is_error) && (tool === null || one.tools.includes(tool))
      return { results: [row, failed].filter(only), has_more: false }
    },
    'GET /api/projects/:team/ai/events/:uuid/': ({ params }): EventDetail => {
      const found = steps.find(({ uuid }) => uuid === params.uuid)
      if (!found) throw fail(404, 'not_found', 'Not found.')
      const { uuid, event, timestamp, distinct_id } = found
      return { uuid, event, timestamp, distinct_id, properties: { $lib: 'posthog-node', ...said[uuid.slice(-1)] } }
    },
    'GET /api/projects/:team/ai/sessions/': () => ({ results: sessions, has_more: false }),
    'GET /api/projects/:team/llm_prompts/': ({ query }) => {
      const search = (query.get('search') ?? '').toLowerCase()
      const by = query.get('created_by')
      const results = [state.versions[0], ...state.others].filter(
        (one): one is Prompt => one !== undefined && `${one.name} ${String(one.prompt)}`.toLowerCase().includes(search) && (by === null || by === String(one.created_by?.id)),
      )
      return { count: results.length, results }
    },
    'GET /api/projects/:team/llm_prompts/archived/': () => state.archived,
    'POST /api/projects/:team/llm_prompts/name/:name/restore/': ({ params }) => {
      const found = state.archived.find(({ name }) => name === params.name)
      if (!found) throw fail(404, 'not_found', 'Not found.')
      if (allVersions(found.name).length > 0) throw fail(409, 'conflict', 'There is a prompt with this name again.')
      state.archived = state.archived.filter((one) => one !== found)
      const versions = found.versions.map((one) => ({ ...one, labels: [], all_labels: [] }))
      if (found.name === 'support-agent') state.versions = versions
      else state.others.push(...versions)
      return versions[0]
    },
    'POST /api/projects/:team/llm_prompts/name/:name/duplicate/': ({ params, body }) => {
      const from = allVersions(params.name ?? '')[0]
      if (!from) throw fail(404, 'not_found', 'Not found.')
      const name = String(body.new_name)
      if (allVersions(name).length > 0) throw fail(400, 'invalid_input', 'There is a prompt with this name already.', 'new_name')
      const made: Prompt = { ...prompt(1, 1, String(from.prompt)), id: name, name, labels: [], all_labels: [] }
      state.others.push(made)
      return made
    },
    'POST /api/projects/:team/llm_prompts/': ({ body }) => {
      const name = String(body.name)
      if (!/^[\w-]+$/.test(name)) throw fail(400, 'invalid_input', 'Use only letters, digits, - and _, at most 255.', 'name')
      const added = { ...prompt(1, 1, String(body.prompt)), id: name, name, labels: [], all_labels: [] }
      state.others.push(added)
      return added
    },
    'GET /api/projects/:team/llm_prompts/resolve/name/:name/': ({ params }): PromptDetail => {
      const other = state.others.find(({ name }) => name === params.name)
      if (other) return { prompt: other, versions: [other], labels: [], referenced_by: [] }
      if (params.name !== 'support-agent' || !state.versions[0]) throw fail(404, 'not_found', 'Not found.')
      return { prompt: state.versions[0], versions: state.versions, labels: labels(), referenced_by: [{ name: 'triage', label: 'production', version: null }] }
    },
    'PATCH /api/projects/:team/llm_prompts/name/:name/': ({ body }) => {
      const last = state.versions[0]
      if (!last) throw fail(404, 'not_found', 'Not found.')
      if (body.base_version !== last.version) throw fail(409, 'conflict', 'Somebody else has published a newer version.')
      const next: Prompt = {
        ...prompt(last.version + 1, last.version + 1, String(body.prompt)),
        labels: [],
        version_description: typeof body.version_description === 'string' ? body.version_description : null,
      }
      state.versions = [next, ...state.versions.map((one) => ({ ...one, is_latest: false }))]
      return next
    },
    'PUT /api/projects/:team/llm_prompts/name/:name/labels/:label/': ({ params, body }) => {
      const { label = '' } = params
      if (label === 'latest') throw fail(400, 'invalid_input', '`latest` is always the newest version and cannot be set.', 'label')
      drop(label)
      state.versions.find(({ version }) => version === body.version)?.labels.push(label)
      return { name: label, version: body.version }
    },
    'DELETE /api/projects/:team/llm_prompts/name/:name/labels/:label/': ({ params }) => drop(params.label ?? ''),
    'POST /api/projects/:team/llm_prompts/name/:name/archive/': ({ params }) => {
      const name = params.name ?? ''
      const versions = allVersions(name)
      const [last] = versions
      if (!last) throw fail(404, 'not_found', 'Not found.')
      state.archived.push({
        name,
        prompt_preview: String(last.prompt),
        version: last.version,
        version_count: versions.length,
        created_by: last.created_by,
        created_at: last.created_at,
        archived_at: '2026-12-22T12:00:00Z',
        can_restore: true,
        versions,
      })
      if (name === 'support-agent') state.versions = []
      else state.others = state.others.filter((one) => one.name !== name)
    },
  }
}
