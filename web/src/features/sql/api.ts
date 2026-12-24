import type { CompletionContext, CompletionResult } from '@codemirror/autocomplete'
import { queryOptions } from '@tanstack/react-query'

import type { QueryNode } from '@/api/query'
import { ApiError, environmentPath, type Page, projectPath, request } from '@/api/request'
import type { PropertyFilter } from '@/components/property-filter'
import type { ImportLoss } from '@/features/insights/loss'

import { statementAt } from './editor/statements'

export interface HogQlFilters {
  dateRange?: { date_from: string | null; date_to: string | null }
  properties?: PropertyFilter[]
  filterTestAccounts?: boolean
}

/** A value for `{variables.code_name}`, below the id of the variable. */
export type QueryVariables = Record<string, { variableId: string; code_name: string; value: unknown; isNull?: boolean }>

/** The `kind` and what else PostHog stores in it is kept as it is. */
export interface HogQlNode extends QueryNode {
  query: string
  filters?: HogQlFilters
  variables?: QueryVariables
}

export interface SchemaColumn {
  name: string
  type: string
  about: string
}
export interface SchemaTable {
  name: string
  about: string
  columns: SchemaColumn[]
  /** Reached with a dot, such as `person.properties`. */
  joins: { name: string; table: string; group_type_index: number | null }[]
}

export const schemaQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['sql-schema', teamId],
    queryFn: ({ signal }) =>
      request<{ tables: SchemaTable[]; exchange_rates_until: string }>('GET', environmentPath(teamId, 'query/schema/'), { signal }),
    staleTime: 10 * 60_000,
  })

export interface Problem {
  message: string
  suggestion: string | null
  /** Positions as JavaScript counts them. Both 0: the whole text. */
  start: number
  end: number
}

export const validationQuery = (
  teamId: number,
  body: { query: string; filters?: HogQlFilters | undefined; variables?: QueryVariables | undefined },
) =>
  queryOptions({
    queryKey: ['sql-validation', teamId, body],
    queryFn: ({ signal }) =>
      request<{ valid: boolean; errors: Problem[]; columns: string[] }>(
        'POST',
        environmentPath(teamId, 'query/validate/'),
        { body, signal },
      ),
    enabled: body.query.trim() !== '',
    staleTime: Infinity,
    gcTime: 60_000,
    retry: false,
  })

interface Suggestion {
  label: string
  insert: string
  kind: 'table' | 'column' | 'property' | 'function' | 'event' | 'keyword'
  detail: string
  start: number
  end: number
}

/** The icons that CodeMirror has. */
const ICONS = {
  table: 'class',
  column: 'property',
  property: 'variable',
  function: 'function',
  event: 'text',
  keyword: 'keyword',
} as const

const PLACEHOLDERS: [name: string, detail: string][] = [
  ['filters', 'Date range and filters'],
  ['filters.dateRange.from', 'Start of the date range'],
  ['filters.dateRange.to', 'End of the date range'],
]

/** What can be written at the cursor. `variables` are the names that `{variables.` can have. */
export async function complete(
  teamId: number,
  variables: readonly string[],
  context: CompletionContext,
): Promise<CompletionResult | null> {
  const placeholder = context.matchBefore(/\{\s*[\w.]*/)
  if (placeholder) {
    const typed = /[\w.]*$/.exec(placeholder.text)?.[0] ?? ''
    const known = [...PLACEHOLDERS, ...variables.map((name) => [`variables.${name}`, 'Variable'] as const)]
    return {
      from: context.pos - typed.length,
      options: known.map(([label, detail]) => ({ label, detail, type: 'constant' })),
      validFor: /^[\w.]*$/,
    }
  }
  if (!context.explicit && !context.matchBefore(/[\w$.'"`]$/)) return null
  const abort = new AbortController()
  context.addEventListener('abort', () => abort.abort())
  // Only the statement at the cursor: the server knows no others beside it.
  const text = context.state.doc.toString()
  const range = statementAt(text, context.pos)
  const isIn = range !== null && range.from <= context.pos && !text.slice(range.to, context.pos).includes(';')
  const start = isIn ? range.from : context.pos
  const query = isIn ? text.slice(start, Math.max(range.to, context.pos)) : ''
  try {
    const { suggestions } = await request<{ suggestions: Suggestion[] }>(
      'POST',
      environmentPath(teamId, 'query/autocomplete/'),
      { body: { query, position: context.pos - start }, signal: abort.signal },
    )
    const [first] = suggestions
    if (!first) return null
    return {
      from: start + first.start,
      to: start + first.end,
      // The server has sorted them already.
      filter: false,
      options: suggestions.map(({ label, insert, kind, detail }) => ({
        label,
        detail,
        type: ICONS[kind],
        apply: insert,
      })),
    }
  } catch {
    // The text can be written without help.
    return null
  }
}

export interface Variable {
  id: string
  name: string
  code_name: string
  type: 'String' | 'Number' | 'Boolean' | 'List' | 'Date'
  default_value: unknown
  /** The choices of a `List`. */
  values: unknown[] | null
  /** The value is a list. */
  is_multi: boolean
  /** Gives the choices instead of `values`: the first column, with a label in the second one. */
  values_query: string | null
}

export const variablesQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['insight-variables', teamId],
    queryFn: ({ signal }) =>
      request<Page<Variable>>('GET', projectPath(teamId, 'insight_variables/'), { signal }),
    select: ({ results }) => results,
    staleTime: 60_000,
  })

export const createVariable = (teamId: number, body: Omit<Variable, 'id' | 'code_name'>) =>
  request<Variable>('POST', projectPath(teamId, 'insight_variables/'), { body })

export const updateVariable = (teamId: number, id: string, body: Partial<Omit<Variable, 'id' | 'code_name'>>) =>
  request<Variable>('PATCH', projectPath(teamId, `insight_variables/${id}/`), { body })

export const deleteVariable = (teamId: number, id: string) => request<void>('DELETE', projectPath(teamId, `insight_variables/${id}/`))

export interface VariableUse {
  id: number
  short_id: string
  name: string
  created_at: string
  last_modified_at: string
  last_viewed_at: string | null
}

/** The insights that would no longer work without a variable. */
export const variableUsesQuery = (teamId: number, id: string) =>
  queryOptions({
    queryKey: ['insight-variables', teamId, 'uses', id],
    queryFn: ({ signal }) => request<Page<VariableUse>>('GET', projectPath(teamId, `insight_variables/${id}/insights/`), { signal }),
    select: ({ results }) => results,
  })

export interface Insight {
  id: number
  short_id: string
  name: string
  description: string
  query: QueryNode | null
  import_loss?: ImportLoss
}

const insightPath = (teamId: number, id: string) => projectPath(teamId, `insights/${encodeURIComponent(id)}/`)

export async function getInsight(teamId: number, id: string): Promise<Insight> {
  try {
    return await request<Insight>('GET', insightPath(teamId, id))
  } catch (error) {
    if (error instanceof ApiError && error.status === 404) throw new Error('This insight does not exist any more.')
    throw error
  }
}

export const createInsight = (teamId: number, body: { name: string; description: string; query: QueryNode; copy_of?: number; dashboards?: number[] }) =>
  request<Insight>('POST', projectPath(teamId, 'insights/'), { body: { ...body, saved: true } })

export const updateInsight = (teamId: number, id: string, body: { query?: QueryNode; name?: string; description?: string }) =>
  request<Insight>('PATCH', insightPath(teamId, id), { body })

export interface Version {
  id: string
  sql: string
  created_at: string
  user: { first_name: string; email: string } | null
}

/** The SQL of an insight each time it was saved, the newest first. */
export const versionsQuery = (teamId: number, shortId: string) =>
  queryOptions({
    // Below the key of the insights, so that saving one also asks for these again.
    queryKey: ['insights', teamId, 'versions', shortId],
    queryFn: ({ signal }) => request<Page<Version>>('GET', projectPath(teamId, `insights/${encodeURIComponent(shortId)}/versions/`), { signal }),
    select: ({ results }) => results,
  })
