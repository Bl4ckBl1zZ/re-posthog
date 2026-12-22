import { formatDateTime, formatRelative } from '@/lib/format'

import { Tooltip } from './tooltip'

/** `5m ago`, with the exact time as help. */
export function TimeAgo({ value, empty = 'Never' }: { value: string | null | undefined; empty?: string }) {
  if (!value) return <span className="text-muted">{empty}</span>
  return (
    <Tooltip content={formatDateTime(value)}>
      <time dateTime={value} tabIndex={0} className="rounded-sm whitespace-nowrap">
        {formatRelative(value)}
      </time>
    </Tooltip>
  )
}
