import { dashboards } from '@/features/dashboards/mock'
import { fail, type MockFeature } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { Insight, SchemaTable, Variable } from './api'

const column = (name: string, type: string, about: string) => ({ name, type, about })
const TABLES: SchemaTable[] = [
  {
    name: 'events',
    about: 'All events',
    columns: [
      column('uuid', 'UUID', 'Id of the event'),
      column('event', 'String', 'Name of the event, such as $pageview'),
      column('properties', 'JSON', 'Properties of the event'),
      column('timestamp', 'DateTime', 'When it happened'),
      column('distinct_id', 'String', 'Id the SDK gave to the user'),
    ],
    joins: [
      { name: 'person', table: 'persons', group_type_index: null },
      { name: 'company', table: 'groups', group_type_index: 0 },
    ],
  },
  {
    name: 'persons',
    about: 'All persons',
    columns: [
      column('id', 'UUID', 'Id of the person'),
      column('created_at', 'DateTime', 'When the person was first seen'),
      column('properties', 'JSON', 'Current properties'),
    ],
    joins: [],
  },
  {
    name: 'groups',
    about: 'All groups',
    columns: [column('key', 'String', 'Key of the group'), column('properties', 'JSON', 'Current properties')],
    joins: [],
  },
]

/** The texts that the fake server knows an answer to. */
export const DEMO = {
  daily: 'SELECT toDate(timestamp) AS day, properties.$browser AS browser, count() AS events\nFROM events\nGROUP BY day, browser\nORDER BY day',
  top: 'SELECT event, count() AS total FROM events GROUP BY event ORDER BY total DESC',
  slow: 'SELECT count() FROM events WHERE slow',
  variable: 'SELECT event FROM events WHERE event = {variables.event_name} LIMIT 3',
  filtered: 'SELECT count() AS total FROM events WHERE {filters}',
}

const BROWSERS = ['Chrome', 'Firefox', 'Safari']

const EVENT_NAME: Variable = {
  id: '0195dddd-0000-7000-8000-000000000001',
  name: 'Event name',
  code_name: 'event_name',
  type: 'String',
  default_value: '$pageview',
  values: null,
}

/** The variables are those of the dashboards, whose mock lists them. */
export const sqlData = mockState((world) => {
  const { variables } = dashboards(world)
  variables.push(EVENT_NAME)
  return { insights: [] as Insight[], variables: variables as Variable[] }
})

export const mock: MockFeature = (world) => {
  answerQueries(world, 'sql', {
    HogQLQuery: ({ query, variables }) => {
      if (query === DEMO.daily) {
        const results = Array.from({ length: 14 }, (_, day) =>
          BROWSERS.map((browser, index) => [`2026-12-${String(day + 1).padStart(2, '0')}`, browser, 120 + ((day * 37 + index * 53) % 90)]),
        ).flat()
        return { columns: ['day', 'browser', 'events'], types: [['day', 'Date'], ['browser', 'Nullable(String)'], ['events', 'UInt64']], results }
      }
      if (query === DEMO.top) {
        const results = [['$pageview', 4210], ['=HYPERLINK("x")', 1800], ['order placed', 95]]
        return { columns: ['event', 'total'], types: [['event', 'LowCardinality(String)'], ['total', 'UInt64']], results, hasMore: true }
      }
      if (query === DEMO.variable) {
        const { value } = Object.values(variables as Record<string, { value: string }>)[0] ?? {}
        return { columns: ['event'], types: [['event', 'String']], results: [[value]] }
      }
      if (query === DEMO.filtered) return { columns: ['total'], types: [['total', 'UInt64']], results: [[1234]] }
      if (query === DEMO.slow) {
        return new Promise((resolve) => setTimeout(() => resolve({ columns: ['n'], types: [['n', 'UInt64']], results: [[1]] }), 4000))
      }
      if (String(query).includes('evnt')) {
        throw fail(400, 'invalid_hogql', 'There is no column `evnt`. (line 1, column 8) Did you mean `event`?', 'query')
      }
      return undefined
    },
  })
  const { insights, variables } = sqlData(world)
  const find = (id = '') => {
    const found = insights.find(({ short_id }) => short_id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  return {
    'GET /api/environments/:team/query/schema/': () => ({ tables: TABLES }),
    'POST /api/environments/:team/query/validate/': ({ body }) => {
      const start = String(body.query).indexOf('evnt')
      const errors =
        start < 0 ? [] : [{ message: 'There is no column `evnt`.', suggestion: 'Did you mean `event`?', start, end: start + 4 }]
      return { valid: start < 0, errors, columns: [] }
    },
    'POST /api/environments/:team/query/autocomplete/': ({ body }) => {
      const before = String(body.query).slice(0, Number(body.position))
      const typed = /[\w$]*$/.exec(before)?.[0] ?? ''
      const [start, end] = [before.length - typed.length, before.length]
      const names = /from\s+[\w]*$/i.test(before) ? TABLES : (TABLES[0]?.columns ?? [])
      const kind = names === TABLES ? 'table' : 'column'
      const fitting = names.filter(({ name }) => name.includes(typed.toLowerCase()))
      return { suggestions: fitting.map(({ name, about }) => ({ label: name, insert: name, kind, detail: about, start, end })) }
    },
    'POST /api/projects/:team/insight_variables/': ({ body }) => {
      const code_name = String(body.name).toLowerCase().replaceAll(' ', '_')
      if (variables.some((other) => other.code_name === code_name)) {
        throw fail(400, 'invalid_input', 'A variable with this name exists.', 'name')
      }
      const variable = { ...body, id: `variable-${variables.length + 1}`, code_name } as unknown as Variable
      variables.push(variable)
      return variable
    },
    'POST /api/projects/:team/insights/': ({ body }) => {
      const insight = { ...body, id: insights.length + 1, short_id: `sql${insights.length + 1}` } as unknown as Insight
      insights.push(insight)
      return insight
    },
    'GET /api/projects/:team/insights/:id/': ({ params }) => find(params.id),
    'PATCH /api/projects/:team/insights/:id/': ({ params, body }) => Object.assign(find(params.id), body),
  }
}
