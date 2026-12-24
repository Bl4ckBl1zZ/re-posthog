import { Badge } from '@/components/badge'
import type { Tone } from '@/components/banner'
import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'

import type { Conclusion, Experiment, Status } from './api'

const STATUS: Record<Status, { label: string; tone?: Tone }> = {
  draft: { label: 'Draft' },
  running: { label: 'Running', tone: 'success' },
  paused: { label: 'Paused', tone: 'warning' },
  exposure_frozen: { label: 'Exposure frozen', tone: 'info' },
  stopped: { label: 'Complete', tone: 'info' },
}

export const statusLabel = (status: Status) => STATUS[status].label

interface StatusBadgeProps {
  status?: Status
  experiment?: Pick<Experiment, 'status' | 'archived'>
}

/** One of both. With the whole experiment it also says that one is archived. */
export function StatusBadge({ status, experiment }: StatusBadgeProps) {
  if (experiment?.archived) return <Badge>Archived</Badge>
  const { label, tone } = STATUS[status ?? experiment?.status ?? 'draft']
  return <Badge {...(tone && { tone })}>{label}</Badge>
}

interface ConclusionOption {
  value: Conclusion
  label: string
  description: string
  color: string
}
export const CONCLUSIONS: ConclusionOption[] = [
  { value: 'won', label: 'Won', description: 'The test variant did better than the baseline, with statistical significance.', color: 'bg-success' },
  { value: 'lost', label: 'Lost', description: 'The test variant did worse than the baseline, with statistical significance.', color: 'bg-danger' },
  { value: 'inconclusive', label: 'Inconclusive', description: 'No significant difference between the variants was found.', color: 'bg-warning' },
  { value: 'stopped_early', label: 'Stopped early', description: 'The experiment ended before there was enough data for a decision.', color: 'bg-muted' },
  { value: 'invalid', label: 'Invalid', description: 'A problem with the setup or the data makes the results unusable.', color: 'bg-muted' },
]
const conclusionOf = (value: Conclusion) => CONCLUSIONS.find((option) => option.value === value)
export const conclusionLabel = (value: Conclusion) => conclusionOf(value)?.label ?? value

/** The outcome as a dot with its name. More about it is in the help. */
export function ConclusionMark({ value, comment }: { value: Conclusion; comment?: string | null }) {
  const { label, description, color } = conclusionOf(value) ?? { label: value, description: '', color: 'bg-muted' }
  return (
    <Tooltip content={comment ? `${description} ${comment}` : description}>
      <span tabIndex={0} className="inline-flex items-center gap-1.5 rounded-sm">
        <span aria-hidden className={cx('size-2 shrink-0 rounded-full', color)} />
        {label}
      </span>
    </Tooltip>
  )
}

/** Everybody gets one variant now. */
export function ShippedBadge({ variant }: { variant: string }) {
  return (
    <Tooltip content={`Variant “${variant}” is rolled out to 100% of users`}>
      <span tabIndex={0} className="inline-flex rounded-sm">
        <Badge tone="success">100% rollout</Badge>
      </span>
    </Tooltip>
  )
}

/** What flags allow in a key. While somebody types, a dash at the end stays. */
export const cleanKey = (text: string) => text.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').slice(0, 400)

/** A key for a flag from the name of the experiment. */
export const toKey = (name: string) =>
  name.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 100)
