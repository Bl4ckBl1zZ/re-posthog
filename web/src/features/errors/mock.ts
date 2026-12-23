import { fail, type MockFeature } from '@/testing/mock'

import type { CodeContext, Frame, IssueDetail, IssueEvent, ListedIssue, Numbers, Rule, SymbolSet } from './api'

const at = (minutes: number) => new Date(Date.UTC(2026, 11, 22, 13, 0) - minutes * 60_000).toISOString()

function frame(raw_id: string, name: string, source: string, line: number, in_app: boolean): Frame {
  return { raw_id, mangled_name: 'a', resolved_name: name, source, line, column: 9, in_app, lang: 'javascript', resolved: true }
}

const context: CodeContext = {
  before: [
    { number: 40, line: 'export function total(cart: Cart) {' },
    { number: 41, line: '  const items = cart.items' },
  ],
  line: { number: 42, line: '  return items.map((item) => item.price)' },
  after: [{ number: 43, line: '}' }],
}

const NAMES = [
  ['TypeError', "Cannot read properties of undefined (reading 'map')", 'src/cart.ts'],
  ['TimeoutError', 'The payment service did not answer in time', 'src/checkout/pay.ts'],
  ['ChunkLoadError', 'Loading chunk 42 failed', 'src/app.tsx'],
] as const

function numbers(index: number): Numbers {
  const volume_buckets = Array.from({ length: 30 }, (_, n) => ({
    label: at((30 - n) * 336),
    value: (n * (index + 3)) % 11,
  }))
  const occurrences = volume_buckets.reduce((sum, { value }) => sum + value, 0)
  return { occurrences, users: Math.ceil(occurrences / 3), sessions: Math.ceil(occurrences / 2), volume_buckets }
}

const eventOf = (issue: ListedIssue, index: number): IssueEvent => ({
  uuid: `0195dddd-0000-7000-8000-${String(index).padStart(12, '0')}`,
  timestamp: at(index * 30),
  distinct_id: `user-${index}`,
  person_id: null,
  session_id: `session-${index}`,
  has_recording: index % 2 === 0,
  properties: {
    $browser: 'Chrome',
    $current_url: 'https://shop.example.com/cart',
    $exception_list: [
      {
        type: issue.name,
        value: issue.description,
        mechanism: { handled: false },
        stacktrace: {
          type: 'resolved',
          frames: [
            frame('lib/0', 'renderWithHooks', 'node_modules/react-dom/index.js', 1200, false),
            frame('app/1', 'CartPage', 'src/cart-page.tsx', 18, true),
            frame('app/0', 'total', issue.source ?? 'src/cart.ts', 42, true),
          ],
        },
      },
    ],
  },
})

export const mock: MockFeature = () => {
  let nextId = 100
  let issues: (ListedIssue & IssueDetail)[] = NAMES.map(([name, description, source], index) => ({
    id: `0195eeee-0000-7000-8000-${String(index + 1).padStart(12, '0')}`,
    name,
    description,
    status: 'active',
    severity: index === 0 ? 'high' : null,
    assignee: index === 1 ? { type: 'user', id: 2 } : null,
    first_seen: at(9000 - index * 100),
    resolved_at: null,
    tags: index === 0 ? ['cart'] : [],
    last_seen: at(index * 60),
    library: 'web',
    source,
    aggregations: numbers(index),
    fingerprints: [{ fingerprint: `fingerprint-${index}`, first_seen: at(9000) }],
  }))
  const spikes = { multiplier: 10, threshold: 500, snooze_duration_minutes: 10 }
  const rules = new Map<string, Rule[]>([
    [
      'suppression_rules',
      [
        {
          id: 'r1',
          filters: {
            type: 'AND',
            values: [{ type: 'event', key: '$exception_types', operator: 'exact', value: ['ChunkLoadError'] }],
          },
          description: 'Old tabs after a release',
          assignee: null,
          sampling_rate: 0.9,
          severity: null,
          tag: null,
          order_key: 0,
        },
      ],
    ],
  ])
  let sets: SymbolSet[] = [
    {
      id: 's1',
      ref: '0b6a3f0e-1111-4222-8333-444455556666',
      created_at: at(3000),
      last_used: at(20),
      has_uploaded_file: true,
      failure_reason: null,
      release_version: '1.4.0',
      release_project: 'shop',
    },
    {
      id: 's2',
      ref: 'https://shop.example.com/assets/vendor.js',
      created_at: at(5000),
      last_used: at(60),
      has_uploaded_file: false,
      failure_reason: 'This file has no source map.',
      release_version: null,
      release_project: null,
    },
  ]
  const find = (id: string | undefined) => {
    const issue = issues.find((item) => item.id === id)
    if (!issue) throw fail(404, 'not_found', 'Not found.')
    return issue
  }
  return {
    'POST /api/projects/:team/error_tracking/issues/query': ({ body }) => {
      const search = (typeof body.search === 'string' ? body.search : '').toLowerCase()
      const results = issues.filter(
        (issue) =>
          (body.status === null || issue.status === body.status) &&
          (body.severity === null || issue.severity === body.severity) &&
          (body.tag === null || issue.tags.includes(body.tag as string)) &&
          (body.assignee === null || issue.assignee?.id === body.assignee) &&
          `${issue.name} ${issue.description}`.toLowerCase().includes(search),
      )
      return { count: results.length, results }
    },
    'POST /api/projects/:team/error_tracking/issues/bulk': ({ body }) => {
      const ids = body.ids as string[]
      if (body.action === 'add_tag' || body.action === 'remove_tag') {
        for (const issue of ids.map(find)) {
          const others = issue.tags.filter((tag) => tag !== body.tag)
          issue.tags = body.action === 'add_tag' ? [...others, body.tag as string].toSorted() : others
        }
        return { success: true }
      }
      const change =
        body.action === 'assign'
          ? { assignee: body.assignee }
          : body.action === 'set_severity'
            ? { severity: body.severity }
            : { status: body.status }
      for (const id of ids) Object.assign(find(id), change)
      return { success: true }
    },
    'GET /api/projects/:team/error_tracking/tags': () => ({
      results: [...new Set(['cart', 'payment', ...issues.flatMap(({ tags }) => tags)])].toSorted(),
    }),
    'GET /api/projects/:team/error_tracking/issues/:id': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/error_tracking/issues/:id': ({ params, body }) => Object.assign(find(params.id), body),
    'POST /api/projects/:team/error_tracking/issues/:id/merge': ({ params, body }) => {
      const into = find(params.id)
      const ids = body.ids as string[]
      into.fingerprints.push(...ids.flatMap((id) => find(id).fingerprints))
      issues = issues.filter(({ id }) => !ids.includes(id))
      return into
    },
    'POST /api/projects/:team/error_tracking/issues/:id/split': ({ params, body }) => {
      const from = find(params.id)
      const picked = body.fingerprints as string[]
      const new_issue_ids = picked.map((fingerprint) => {
        const id = `0195eeee-0000-7000-8000-${String(nextId++).padStart(12, '0')}`
        issues.push({ ...from, id, fingerprints: [{ fingerprint, first_seen: from.first_seen }] })
        return id
      })
      from.fingerprints = from.fingerprints.filter(({ fingerprint }) => !picked.includes(fingerprint))
      return { new_issue_ids }
    },
    'POST /api/projects/:team/error_tracking/issues/:id/numbers': ({ params }) => {
      const issue = find(params.id)
      return {
        ...issue.aggregations,
        last_seen: issue.last_seen,
        breakdowns: {
          $browser: [
            { value: 'Chrome', count: 90 },
            { value: 'Firefox', count: 20 },
          ],
          $os: [{ value: 'Windows', count: 70 }],
        },
      }
    },
    'POST /api/projects/:team/error_tracking/issues/:id/events': ({ params, body }) => {
      const issue = find(params.id)
      const offset = Number(body.offset ?? 0)
      return { results: Array.from({ length: 5 }, (_, n) => eventOf(issue, offset + n)), has_more: offset === 0 }
    },
    'POST /api/projects/:team/error_tracking/stack_frames/batch_get': ({ body }) => ({
      results: (body.raw_ids as string[]).map((raw_id) => ({
        raw_id,
        contents: {},
        context: raw_id === 'app/0' ? context : null,
      })),
    }),
    'GET /api/projects/:team/error_tracking/spike_detection_config': () => spikes,
    'PATCH /api/projects/:team/error_tracking/spike_detection_config': ({ body }) => Object.assign(spikes, body),
    'GET /api/projects/:team/error_tracking/rules/:kind': ({ params }) => ({ results: rules.get(params.kind ?? '') ?? [] }),
    'POST /api/projects/:team/error_tracking/rules/:kind': ({ params, body }) => {
      const list = rules.get(params.kind ?? '') ?? []
      const rule = { assignee: null, sampling_rate: 1, severity: null, tag: null, ...body, id: `r${nextId++}`, order_key: list.length } as Rule
      rules.set(params.kind ?? '', [...list, rule])
      return rule
    },
    'PATCH /api/projects/:team/error_tracking/rules/:kind/reorder': ({ params, body }) => {
      const orders = body.orders as Record<string, number>
      const list = rules.get(params.kind ?? '') ?? []
      rules.set(
        params.kind ?? '',
        list.toSorted((a, b) => (orders[a.id] ?? 0) - (orders[b.id] ?? 0)),
      )
      return { success: true }
    },
    'PATCH /api/projects/:team/error_tracking/rules/:kind/:id': ({ params, body }) => {
      const rule = rules.get(params.kind ?? '')?.find(({ id }) => id === params.id)
      if (!rule) throw fail(404, 'not_found', 'Not found.')
      return Object.assign(rule, body)
    },
    'DELETE /api/projects/:team/error_tracking/rules/:kind/:id': ({ params }) => {
      rules.set(
        params.kind ?? '',
        (rules.get(params.kind ?? '') ?? []).filter(({ id }) => id !== params.id),
      )
    },
    'GET /api/projects/:team/error_tracking/symbol_sets': ({ query }) => {
      const results = sets.filter(({ ref }) => ref.includes(query.get('search') ?? ''))
      return { count: results.length, results }
    },
    'DELETE /api/projects/:team/error_tracking/symbol_sets/:id': ({ params }) => {
      sets = sets.filter(({ id }) => id !== params.id)
    },
  }
}
