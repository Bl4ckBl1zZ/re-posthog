import { saveCsv } from '@/charts/core/save-rows'

import { type Log, type LogsFilter, logsPage } from './api'
import { isSet, personOf, sessionOf } from './format'
import { useStored } from './stored'

/** A column before the message, which is always the last one. */
export interface LogColumn {
  /** A name of `FIXED`, or `attributes.<name>`, `resource_attributes.<name>` or `body.<path>`. */
  id: string
  /** What the header says instead. */
  name?: string
  width?: number
}

export const MIN_WIDTH = 80
export const MAX_WIDTH = 2000

export const FIXED: Record<string, { label: string; width: number }> = {
  timestamp: { label: 'Timestamp', width: 180 },
  level: { label: 'Level', width: 80 },
  service: { label: 'Service', width: 150 },
  person: { label: 'Person', width: 200 },
  session: { label: 'Session', width: 280 },
  trace_id: { label: 'Trace ID', width: 280 },
  span_id: { label: 'Span ID', width: 160 },
  event_name: { label: 'Event name', width: 150 },
}
const SOURCES = ['attributes', 'resource_attributes', 'body'] as const
const ATTRIBUTE_WIDTH = 150

export const DEFAULT_COLUMNS: LogColumn[] = [{ id: 'timestamp' }]

export const isColumn = (id: string) =>
  Object.hasOwn(FIXED, id) || SOURCES.some((name) => id.startsWith(`${name}.`) && id.length > name.length + 1)

export const labelOf = ({ id, name }: LogColumn) => {
  if (name !== undefined && name !== '') return name
  return FIXED[id]?.label ?? id.slice(id.indexOf('.') + 1)
}
export const widthOf = ({ id, width }: LogColumn) =>
  Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width ?? FIXED[id]?.width ?? ATTRIBUTE_WIDTH))

function inBody(body: string, path: string): string {
  if (!/^\s*[[{]/.test(body)) return ''
  try {
    let value: unknown = JSON.parse(body)
    for (const part of path.split('.')) {
      if (typeof value !== 'object' || value === null) return ''
      value = (value as Record<string, unknown>)[part]
    }
    if (value === undefined || value === null) return ''
    return typeof value === 'object' ? JSON.stringify(value) : String(value as string | number | boolean)
  } catch {
    return ''
  }
}

/** The text of a cell. The time has its own way, as it depends on the time zone. */
export function valueOf(log: Log, id: string): string {
  switch (id) {
    case 'timestamp':
      return log.timestamp
    case 'level':
      return log.severity_text
    case 'service':
      return log.service_name
    case 'person':
      return personOf(log) ?? ''
    case 'session':
      return sessionOf(log) ?? ''
    case 'trace_id':
    case 'span_id':
      return isSet(log[id]) ? log[id] : ''
    case 'event_name':
      return log.event_name
  }
  const source = SOURCES.find((name) => id.startsWith(`${name}.`))
  if (source === undefined) return ''
  const path = id.slice(source.length + 1)
  return source === 'body' ? inBody(log.body, path) : (log[source][path] ?? '')
}

const isColumns = (value: unknown): value is LogColumn[] =>
  Array.isArray(value) &&
  value.every(
    (item: unknown) => typeof item === 'object' && item !== null && 'id' in item && typeof item.id === 'string' && isColumn(item.id),
  )

/** The columns of this browser. */
export const useLogColumns = () => useStored('columns', DEFAULT_COLUMNS, isColumns)

/** One place to the left (-1) or right (1). */
export function moved<Item>(items: readonly Item[], index: number, by: number): Item[] {
  const next = [...items]
  const to = index + by
  if (index < 0 || to < 0 || to >= next.length) return next
  const [item] = next.splice(index, 1)
  next.splice(to, 0, item as Item)
  return next
}

const MOST = 10_000
const PAGE = 2000
const HEAD = ['timestamp', 'level', 'service', 'message']
const TAIL = ['trace_id', 'span_id', 'attributes', 'resource_attributes']

const extra = (columns: readonly LogColumn[]) => columns.filter(({ id }) => id.includes('.') || id === 'person' || id === 'session')
const toRow = (log: Log, columns: readonly LogColumn[]): unknown[] => [
  log.timestamp,
  log.severity_text,
  log.service_name,
  log.body,
  ...extra(columns).map(({ id }) => valueOf(log, id)),
  log.trace_id,
  log.span_id,
  log.attributes,
  log.resource_attributes,
]

export const saveLogs = (logs: readonly Log[], columns: readonly LogColumn[]) =>
  saveCsv('logs', [...HEAD, ...extra(columns).map(labelOf), ...TAIL], logs.map((log) => toRow(log, columns)))

/** Saves the first logs of a filter. Returns whether there were more. */
export async function exportCsv(teamId: number, filter: LogsFilter, columns: readonly LogColumn[]): Promise<boolean> {
  const logs: Log[] = []
  let after: string | null = null
  do {
    const page = await logsPage(teamId, filter, after, PAGE)
    logs.push(...page.results)
    after = page.nextCursor
  } while (after !== null && logs.length < MOST)
  saveLogs(logs, columns)
  return after !== null
}
