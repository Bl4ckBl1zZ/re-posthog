import type { Span } from './api'
import type { LogColumn } from './columns'
import { useStored } from './stored'

export const KINDS = ['Unspecified', 'Internal', 'Server', 'Client', 'Producer', 'Consumer']
export const kindOf = ({ kind }: Pick<Span, 'kind'>) => KINDS[kind] ?? String(kind)

export const SPAN_FIELDS: Record<string, { label: string; width: number }> = {
  timestamp: { label: 'Timestamp', width: 190 },
  name: { label: 'Name', width: 320 },
  service: { label: 'Service', width: 150 },
  kind: { label: 'Kind', width: 90 },
  duration: { label: 'Duration', width: 90 },
  status: { label: 'Status', width: 80 },
  trace_id: { label: 'Trace ID', width: 140 },
}
export const DEFAULT_SPAN_COLUMNS: LogColumn[] = Object.keys(SPAN_FIELDS).map((id) => ({ id }))
const SOURCES = ['attributes', 'resource_attributes'] as const

export const isSpanColumn = (id: string) =>
  Object.hasOwn(SPAN_FIELDS, id) || SOURCES.some((name) => id.startsWith(`${name}.`) && id.length > name.length + 1)
export const isAttribute = (id: string) => id.includes('.')

export const spanLabel = ({ id, name }: LogColumn) => name || (SPAN_FIELDS[id]?.label ?? id.slice(id.indexOf('.') + 1))
export const spanWidth = ({ id, width }: LogColumn) => Math.min(2000, Math.max(80, width ?? SPAN_FIELDS[id]?.width ?? 200))

export function attributeOf(span: Span, id: string): string {
  const source = SOURCES.find((name) => id.startsWith(`${name}.`))
  return source === undefined ? '' : (span[source][id.slice(source.length + 1)] ?? '')
}

/** The row of a trace whose first span never came. */
export const isOrphan = ({ is_root_span, trace_span_count }: Span) => trace_span_count !== undefined && !is_root_span

const isColumns = (value: unknown): value is LogColumn[] =>
  Array.isArray(value) &&
  value.every((item: unknown) => typeof item === 'object' && item !== null && 'id' in item && typeof item.id === 'string' && isSpanColumn(item.id))

export const useSpanColumns = () => useStored('span-columns', DEFAULT_SPAN_COLUMNS, isColumns)

/** PostHog's form of the columns of a view. */
export const toSpanViewColumns = (columns: readonly LogColumn[]) =>
  columns.map(({ id, name, width }) => ({
    id,
    type: isAttribute(id) ? 'attribute' : id,
    ...(isAttribute(id) && { expression: id }),
    ...(name && { name }),
    ...(width !== undefined && { width }),
  }))

export function fromSpanViewColumns(saved: unknown): LogColumn[] | null {
  if (!Array.isArray(saved)) return null
  const columns = saved.flatMap((item: unknown): LogColumn[] => {
    if (typeof item !== 'object' || item === null) return []
    const { id, type, expression, width } = item as Record<string, unknown>
    const key = [expression, type, id].find((one): one is string => typeof one === 'string' && isSpanColumn(one))
    return key === undefined ? [] : [{ id: key, ...(typeof width === 'number' && { width }) }]
  })
  return columns.length > 0 ? columns : null
}
