import type { PropertyFilter } from '@/components/property-filter'
import { quoteName } from '@/features/sql/node'
import { DATE_UNITS, isAbsoluteDate, parseRolling } from '@/lib/date-range'

import { codeOf, type EventFilters, titleOf } from './explore'

const text = (value: unknown) => `'${String(value).replaceAll('\\', '\\\\').replaceAll("'", "\\'")}'`
const several = (values: readonly unknown[]) => values.map(text).join(', ')

function dateOf(value: string): string | null {
  if (isAbsoluteDate(value)) return `toDateTime(${text(value.slice(0, 19).replace('T', ' '))})`
  if (value === 'dStart') return 'toStartOfDay(now())'
  const rolling = parseRolling(value)
  return rolling && `now() - INTERVAL ${rolling.count} ${DATE_UNITS[rolling.unit].toUpperCase()}`
}

function conditionOf(filter: PropertyFilter): string | null {
  if (filter.type === 'hogql') return `(${filter.key})`
  const names: Record<string, string> = {
    event: `properties.${quoteName(filter.key)}`,
    feature: `properties.${quoteName(filter.key)}`,
    person: `person.properties.${quoteName(filter.key)}`,
    session: `session.${quoteName(filter.key)}`,
    event_metadata: quoteName(filter.key),
  }
  const name = names[filter.type]
  if (name === undefined) return null
  const values = [filter.value].flat()
  switch (filter.operator ?? 'exact') {
    case 'exact':
      return `toString(${name}) IN (${several(values)})`
    case 'is_not':
      return `(${name} IS NULL OR toString(${name}) NOT IN (${several(values)}))`
    case 'icontains':
      return `(${values.map((value) => `toString(${name}) ILIKE ${text(`%${String(value)}%`)}`).join(' OR ')})`
    case 'not_icontains':
      return `(${name} IS NULL OR NOT (${values.map((value) => `toString(${name}) ILIKE ${text(`%${String(value)}%`)}`).join(' OR ')}))`
    case 'is_set':
      return `${name} IS NOT NULL`
    case 'is_not_set':
      return `${name} IS NULL`
    case 'gt':
      return `toFloat(${name}) > ${Number(values[0])}`
    case 'lt':
      return `toFloat(${name}) < ${Number(values[0])}`
    default:
      return null
  }
}

/** The same rows as SQL, to go on with in the editor. Null if a part of the query cannot be written so. */
export function toSql(filters: EventFilters, columns: readonly string[], scope: readonly string[] = []): string | null {
  // Who is a test user is a setting of the project and not part of the query.
  if (filters.withoutTests) return null
  const { range } = filters
  const from = range.date_from === null || range.date_from === 'all' ? '' : dateOf(range.date_from)
  const to = range.date_to === null ? '' : dateOf(range.date_to.length === 10 ? `${range.date_to} 23:59:59` : range.date_to)
  const conditions = filters.properties.map(conditionOf)
  if (from === null || to === null || conditions.includes(null)) return null
  const where = [
    ...scope,
    ...(from ? [`timestamp >= ${from}`] : []),
    ...(to ? [`timestamp <= ${to}`] : []),
    ...(filters.event === null ? [] : [`event = ${text(filters.event)}`]),
    ...(filters.action === null ? [] : [`matchesAction(${filters.action})`]),
    ...conditions,
  ]
  const select = columns.map((column) => {
    const code = codeOf(column)
    return /^[\w$]+$/.test(code) ? code : `${code} AS ${quoteName(titleOf(column))}`
  })
  const by = filters.sort === null ? 'timestamp' : codeOf(filters.sort)
  return [
    'SELECT',
    select.map((column) => `  ${column}`).join(',\n'),
    'FROM events',
    ...(where.length > 0 ? [`WHERE ${where.join('\n  AND ')}`] : []),
    `ORDER BY ${by} ${filters.ascending ? 'ASC' : 'DESC'}`,
    'LIMIT 100',
  ].join('\n')
}
