import { formatDate, formatNumber, plural } from '@/lib/format'

import type { InstanceStatus } from './api'

const UNITS = ['bytes', 'KB', 'MB', 'GB', 'TB']

/** `1.5 GB`, with 1024 bytes in a KB. */
export function formatBytes(bytes: number): string {
  const step = Math.min(UNITS.length - 1, bytes < 1 ? 0 : Math.floor(Math.log2(bytes) / 10))
  const value = bytes / 1024 ** step
  return `${step === 0 || value >= 100 ? formatNumber(Math.round(value)) : value.toFixed(1)} ${UNITS[step]}`
}

export function formatSeconds(seconds: number): string {
  if (seconds < 60) return `${Math.round(seconds)} s`
  if (seconds < 3600) return `${Math.round(seconds / 60)} min`
  return seconds < 172_800 ? `${(seconds / 3600).toFixed(1)} h` : `${Math.round(seconds / 86_400)} days`
}

const LATE = 300

/** What somebody has to look at. */
export function warnings(status: InstanceStatus): string[] {
  const texts: string[] = []
  if (status.log_failure) texts.push(`No events are accepted: ${status.log_failure}`)
  for (const [part, reason] of Object.entries(status.ingestion.stopped)) texts.push(`${part} has stopped: ${reason}`)
  for (const { stream, level, problems } of status.log) {
    if (level === 'full') texts.push(`The log for ${stream} is full, so new data is refused.`)
    else if (level === 'critical') texts.push(`The log for ${stream} is nearly full.`)
    for (const problem of problems) texts.push(`Log for ${stream}: ${problem}`)
  }
  if (status.places.warning) texts.push(`${status.places.warning[0]!.toUpperCase()}${status.places.warning.slice(1)}.`)
  if (status.unreadable) {
    const { files, bytes, since, deleted_at } = status.unreadable
    texts.push(
      `Some events cannot be read: ${plural(files, 'file')}, ${formatBytes(bytes)}, since ${formatDate(since)}. They are deleted from ` +
        `${formatDate(deleted_at)} on. To keep them, copy them before, as the operations guide says.`,
    )
  }
  if (!status.postgres.version) texts.push('Postgres does not answer.')
  if (!status.clickhouse.version) texts.push('ClickHouse does not answer.')
  if (status.ingestion.ingest.seconds > LATE) {
    texts.push(`Events are stored ${formatSeconds(status.ingestion.ingest.seconds)} late.`)
  }
  // One alone can be a moment without memory.
  if (status.ingestion.inserts_without_sessions > 2) {
    texts.push(
      `Sessions are not made together with their events: the last ${formatNumber(status.ingestion.inserts_without_sessions)} times, ClickHouse could not write them. ` +
        'No event is lost, and the sessions are made later, but queries about them are slow. Look for "stored without their sessions" in the log of the server.',
    )
  }
  for (const { name, free_bytes, total_bytes } of status.disks) {
    if (total_bytes > 0 && free_bytes / total_bytes < 0.1) {
      texts.push(`The disk of ${name === 'data' ? 'the server' : name} has only ${formatBytes(free_bytes)} left.`)
    }
  }
  return texts
}
