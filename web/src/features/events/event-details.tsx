import type { PropertyFilter } from '@/components/property-filter'
import { SidePanel } from '@/components/side-panel'
import { formatDateTime } from '@/lib/format'
import { eventLabel } from '@/lib/labels'

import { EventBody } from './event-body'
import { type EventKey, useFullEvent } from './explore'

interface EventDetailsProps {
  teamId: number
  timezone: string
  /** Which event is open. */
  eventKey: EventKey | null
  onClose: () => void
  onFilter: (filter: PropertyFilter) => void
}

/** The event that a link leads to, which may not be in the list at all. */
export function EventDetails({ teamId, timezone, eventKey, onClose, onFilter }: EventDetailsProps) {
  const name = useFullEvent(teamId, eventKey).data?.event.event
  return (
    <SidePanel
      open={eventKey !== null}
      onClose={onClose}
      title={name === undefined ? 'Event' : eventLabel(name)}
      description={eventKey && formatDateTime(eventKey.timestamp, timezone)}
      contentKey={eventKey?.uuid ?? ''}
      size="lg"
    >
      {eventKey && <EventBody withPerson teamId={teamId} timezone={timezone} eventKey={eventKey} onFilter={onFilter} />}
    </SidePanel>
  )
}
