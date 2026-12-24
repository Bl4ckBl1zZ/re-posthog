import type { Tone } from '@/components/banner'
import { Badge } from '@/components/badge'

import type { Alert } from './api'

const STATES: Record<Alert['state'], { label: string; tone?: Tone }> = {
  Firing: { label: 'Firing', tone: 'danger' },
  'Not firing': { label: 'Not firing', tone: 'success' },
  Errored: { label: 'Errored', tone: 'danger' },
  Snoozed: { label: 'Snoozed', tone: 'info' },
}

export function StateBadge({ state, enabled = true }: { state: Alert['state']; enabled?: boolean }) {
  if (!enabled) return <Badge>Disabled</Badge>
  const { label, tone } = STATES[state]
  return <Badge {...(tone && { tone })}>{label}</Badge>
}

const SENT: Record<string, { label: string; tone?: Tone }> = {
  accepted: { label: 'Sent', tone: 'success' },
  success: { label: 'Sent', tone: 'success' },
  completed: { label: 'Sent', tone: 'success' },
  waiting: { label: 'Waiting' },
  sending: { label: 'Sending' },
  starting: { label: 'On its way' },
  failed: { label: 'Failed', tone: 'danger' },
  unknown: { label: 'Not confirmed', tone: 'warning' },
  skipped: { label: 'Left out' },
}

export function SentBadge({ status }: { status: string }) {
  const { label, tone } = SENT[status] ?? { label: status }
  return <Badge {...(tone && { tone })}>{label}</Badge>
}

const DELIVERIES: Record<string, { label: string; tone?: Tone }> = {
  starting: { label: 'Starting' },
  completed: { label: 'Completed', tone: 'success' },
  failed: { label: 'Failed', tone: 'danger' },
  skipped: { label: 'Skipped', tone: 'warning' },
}

/** How a whole report went, and not what one of its recipients got. */
export function DeliveryBadge({ status }: { status: string }) {
  const { label, tone } = DELIVERIES[status] ?? { label: status }
  return <Badge {...(tone && { tone })}>{label}</Badge>
}
