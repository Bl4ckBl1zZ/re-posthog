import { Badge } from '@/components/badge'

import type { Conclusion, Experiment, Status } from './api'

const STATUS = {
  draft: { label: 'Draft', tone: undefined },
  running: { label: 'Running', tone: 'success' },
  paused: { label: 'Paused', tone: 'warning' },
  exposure_frozen: { label: 'Frozen', tone: 'info' },
  stopped: { label: 'Ended', tone: 'info' },
} as const

export const statusLabel = (status: Status) => STATUS[status].label

export function StatusBadge({ experiment: { status, archived } }: { experiment: Pick<Experiment, 'status' | 'archived'> }) {
  if (archived) return <Badge>Archived</Badge>
  const { label, tone } = STATUS[status]
  return <Badge {...(tone && { tone })}>{label}</Badge>
}

export const CONCLUSIONS: { value: Conclusion; label: string }[] = [
  { value: 'won', label: 'Won' },
  { value: 'lost', label: 'Lost' },
  { value: 'inconclusive', label: 'Inconclusive' },
  { value: 'stopped_early', label: 'Stopped early' },
  { value: 'invalid', label: 'Invalid' },
]
export const conclusionLabel = (value: Conclusion) => CONCLUSIONS.find((option) => option.value === value)?.label ?? value

/** A key for a flag from the name of the experiment. */
export const toKey = (name: string) =>
  name.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 100)
