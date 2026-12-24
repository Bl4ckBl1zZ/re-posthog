import { useQuery } from '@tanstack/react-query'

import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Tooltip } from '@/components/tooltip'
import { eventByNameQuery } from '@/features/definitions/api'
import { formatRelative } from '@/lib/format'

const MONTH = 30 * 86_400_000

/** Says when the event of a match group no longer comes, as the group then matches nothing without a word. */
export function EventHealth({ event }: { event: string | null | undefined }) {
  const teamId = useTeamId()
  const { data } = useQuery({ ...eventByNameQuery(teamId, event ?? ''), enabled: Boolean(event) })
  if (!event || data === undefined) return null
  const seen = data?.last_seen_at ?? null
  if (seen !== null && Date.now() - Date.parse(seen) < MONTH) return null
  const text =
    seen === null
      ? 'This event was not seen yet, or somebody deleted its definition. This match group matches nothing new.'
      : `This event was last seen ${formatRelative(seen)}. This match group matches nothing newer than that.`
  return (
    <Tooltip content={text}>
      <span tabIndex={0} className="rounded-sm">
        <Badge tone="warning">{seen === null ? 'Not seen' : 'Stale'}</Badge>
        <span className="sr-only">{text}</span>
      </span>
    </Tooltip>
  )
}
