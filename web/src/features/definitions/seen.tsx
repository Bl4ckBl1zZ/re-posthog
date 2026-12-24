import { TimeAgo } from '@/components/time'

const HOUR = 3_600_000

/** The server only keeps the hour, so minutes would be made up. */
export function Seen({ value }: { value: string | null }) {
  if (value !== null && Date.now() - Date.parse(value) < HOUR) return 'this hour'
  return <TimeAgo value={value} />
}
