import type { TaxonomicGroup, TaxonomicItem } from '@/components/taxonomic-picker'
import { quoteName } from '@/features/sql/node'

import { codeOf, titleOf } from './explore'

/** What the columns of a table can be, for the dialog and the menus of the titles. */
export interface ColumnKind {
  groups: TaxonomicGroup[]
  /** HogQL for something that was picked. */
  toColumn: (item: TaxonomicItem) => string
  titleOf: (column: string) => string
  /** Leaves out what this table does not have. */
  accept?: (item: TaxonomicItem) => boolean
}

const isPlainColumn = (value: string) => /^[\w$]+$/.test(value)

export const EVENT_COLUMNS: ColumnKind = {
  groups: ['event_properties', 'feature_flags', 'person_properties', 'session_properties', 'event_metadata', 'sql'],
  toColumn: ({ group, name, value, groupTypeIndex }) => {
    const key = quoteName(String(value))
    switch (group) {
      case 'event_properties':
      case 'feature_flags':
        return `properties.${key}`
      case 'person_properties':
        return `person.properties.${key}`
      case 'session_properties':
        return `session.${key}`
      case 'group_properties':
        return `group_${groupTypeIndex ?? 0}.properties.${key}`
      case 'event_metadata':
        return isPlainColumn(name) ? name : key
      default:
        return String(value)
    }
  },
  titleOf,
}

export const SESSION_COLUMNS: ColumnKind = {
  groups: ['session_properties', 'sql'],
  toColumn: ({ group, value }) => (group === 'session_properties' ? quoteName(String(value)) : String(value)),
  titleOf: (column) => {
    const code = codeOf(column)
    return column.includes('--') ? titleOf(column) : (SESSION_TITLES[code] ?? titleOf(`session.${code}`))
  },
}
const SESSION_TITLES: Record<string, string> = {
  session_id: 'Session ID',
  distinct_id: 'Person',
  $start_timestamp: 'Start time',
  $end_timestamp: 'End time',
  $session_duration: 'Duration',
  $entry_current_url: 'Entry URL',
  $exit_current_url: 'Exit URL',
  $pageview_count: 'Pageviews',
  $is_bounce: 'Bounced',
}

const ofProperties = (group: TaxonomicGroup): ColumnKind => ({
  groups: [group, 'sql'],
  toColumn: ({ group: from, value }) => (from === group ? `properties.${quoteName(String(value))}` : String(value)),
  titleOf: (column) => {
    const code = codeOf(column)
    // Known names have the titles of a person here, and not of an event.
    return column.includes('--') || !code.startsWith('properties.') ? titleOf(column) : titleOf(group === 'person_properties' ? `person.${code}` : code)
  },
})
export const PERSON_COLUMNS = ofProperties('person_properties')
/** Each type of group has properties of its own. */
export const groupColumns = (index: number): ColumnKind => {
  const kind = ofProperties('group_properties')
  return {
    ...kind,
    // It is no column of the table, but what every group is shown by.
    titleOf: (column) => (column === 'name' ? 'Name' : kind.titleOf(column)),
    accept: ({ group, groupTypeIndex }) => group !== 'group_properties' || groupTypeIndex === index,
  }
}
