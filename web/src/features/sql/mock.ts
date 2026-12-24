import { dashboards } from '@/features/dashboards/mock'
import { insights as allInsights } from '@/features/insights/mock'
import { fail, type MockFeature } from '@/testing/mock'
import { answerQueries } from '@/testing/query'
import { mockState } from '@/testing/state'

import type { SchemaTable, Variable, VariableUse, Version } from './api'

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
  browsers: 'SELECT DISTINCT properties.$browser FROM events',
  heat: 'SELECT country, browser, count() AS n FROM events GROUP BY country, browser',
  boxes: 'SELECT day, min, p25, median, mean, p75, max FROM spread',
  points: 'SELECT pages, seconds FROM visits',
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
  is_multi: false,
  values_query: null,
}

/** Variables and insights are those of the dashboards and insights, whose mocks have the endpoints. */
export const sqlData = mockState((world) => {
  const { variables } = dashboards(world)
  // A copy, as tests change it.
  variables.push({ ...EVENT_NAME })
  /** By the short id of the insight, the newest first. */
  const versions: Record<string, Version[]> = {}
  return { insights: allInsights(world).items, variables, versions }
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
      if (query === DEMO.browsers) return { columns: ['browser', 'label'], types: [], results: [['ch', 'Chrome'], ['ff', 'Firefox'], ['ch', 'Again'], [null]] }
      if (query === DEMO.heat) {
        const results = [['DE', 'Chrome', 40], ['DE', 'Firefox', 12], ['FR', 'Chrome', 25], ['FR', null, 3]]
        return { columns: ['country', 'browser', 'n'], types: [['country', 'String'], ['browser', 'Nullable(String)'], ['n', 'UInt64']], results }
      }
      if (query === DEMO.boxes) {
        const names = ['day', 'min', 'p25', 'median', 'mean', 'p75', 'max']
        const results = [['Mon', 1, 4, 6, 7, 9, 40], ['Tue', 2, 3, 5, 5.5, 8, 11]]
        return { columns: names, types: names.map((name, index) => [name, index === 0 ? 'String' : 'Float64']), results }
      }
      if (query === DEMO.points) {
        const results = Array.from({ length: 30 }, (_, index) => [index + 1, 20 + ((index * 37) % 60) + index * 4])
        return { columns: ['pages', 'seconds'], types: [['pages', 'UInt64'], ['seconds', 'UInt64']], results }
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
  const { variables, versions, insights } = sqlData(world)
  const findVariable = (id: string | undefined) => {
    const found = variables.find((one) => one.id === id)
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  return {
    'GET /api/environments/:team/query/schema/': () => ({ tables: TABLES, exchange_rates_until: '2026-12-22' }),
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
    'PATCH /api/projects/:team/insight_variables/:id/': ({ params, body }) => Object.assign(findVariable(params.id), body),
    'DELETE /api/projects/:team/insight_variables/:id/': ({ params }) => {
      variables.splice(variables.indexOf(findVariable(params.id)), 1)
      return undefined
    },
    'GET /api/projects/:team/insight_variables/:id/insights/': ({ params }) => {
      const { id } = findVariable(params.id)
      const uses = insights.filter(({ query }) => JSON.stringify(query ?? null).includes(`"${id}"`))
      const results = uses.map((insight): VariableUse => ({
        id: insight.id,
        short_id: insight.short_id,
        name: insight.name,
        created_at: insight.created_at,
        last_modified_at: insight.last_modified_at,
        last_viewed_at: insight.last_viewed_at,
      }))
      return { count: results.length, next: null, previous: null, results }
    },
    'GET /api/projects/:team/insights/:id/versions/': ({ params }) => {
      const results = versions[params.id ?? ''] ?? []
      return { count: results.length, next: null, previous: null, results }
    },
  }
}
