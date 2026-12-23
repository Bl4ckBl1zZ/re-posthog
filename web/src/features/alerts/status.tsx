import type { Tone } from '@/components/banner'
import { Badge } from '@/components/badge'

import type { Alert } from './api'

const STATES: Record<Alert['state'], { label: string; tone?: Tone }> = {
  Firing: { label: 'Firing', tone: 'danger' },
  'Not firing': { label: 'All well', tone: 'success' },
  Errored: { label: 'Broken', tone: 'warning' },
  Snoozed: { label: 'Snoozed', tone: 'info' },
}

export function StateBadge({ state, enabled = true }: { state: Alert['state']; enabled?: boolean }) {
  if (!enabled) return <Badge>Off</Badge>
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
