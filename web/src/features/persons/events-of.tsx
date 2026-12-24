import type { EventSearch } from '@/features/events/event-search'
import { EventsTable } from '@/features/events/events-table'
import { codeOf, type Scope } from '@/features/events/explore'
import { useProjectColumns } from '@/features/events/project-columns'
import type { ViewContext } from '@/features/events/views'

interface EventsOfProps {
  label: string
  context: ViewContext
  search: EventSearch
  onChange: (change: Partial<EventSearch>) => void
  scope: Scope
  scopeSql: readonly string[]
  /** For the link to the recordings. */
  replay: Record<string, unknown>
  /** Every row has the same person, so it says nothing. */
  hidePerson?: boolean
}

/** The explorer with the events of one person or group of the last day. */
export function EventsOf({ hidePerson = false, ...props }: EventsOfProps) {
  const { columns } = useProjectColumns()
  const shown = hidePerson ? columns.filter((column) => codeOf(column) !== 'person_display_name') : columns
  return <EventsTable {...props} canReset defaults={{ columns: shown, date_from: '-24h' }} />
}
