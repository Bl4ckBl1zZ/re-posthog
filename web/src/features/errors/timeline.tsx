import { Activity, Eye, Footprints, type LucideIcon, TriangleAlert } from 'lucide-react'
import { useState } from 'react'

import { useQueryRun } from '@/api/query'
import { useCurrentProject } from '@/app/session'
import { Button } from '@/components/button'
import { QueryView } from '@/components/query-view'
import { EmptyState } from '@/components/states'
import { cx } from '@/lib/cx'
import { formatDateTime, plural } from '@/lib/format'
import { eventLabel } from '@/lib/labels'

import type { IssueEvent } from './api'

type Kind = 'step' | 'exception' | 'page' | 'event'

const KINDS: Record<Kind, { label: string; icon: LucideIcon }> = {
  step: { label: 'Steps', icon: Footprints },
  exception: { label: 'Exceptions', icon: TriangleAlert },
  page: { label: 'Page views', icon: Eye },
  event: { label: 'Custom events', icon: Activity },
}

interface Entry {
  id: string
  kind: Kind
  /** In milliseconds. */
  at: number
  title: string
  detail: string
}

type Row = [uuid: string, event: string, timestamp: string, url: string | null, screen: string | null, type: string | null, value: string | null]

/** What people see of an event that the library sends by itself says little about what they did. */
const LEFT_OUT = ['$pageleave', '$web_vitals', '$feature_flag_called', '$set', '$identify', '$groupidentify', '$$heatmap', '$performance_event']
/** As many of each side. The page shows what happened around one exception, not a whole visit. */
const BEFORE = 200
const AFTER = 50

const COLUMNS = `uuid, event, timestamp, properties.$current_url AS url, properties.$screen_name AS screen,
  JSONExtractString(properties.$exception_types, 1) AS type, JSONExtractString(properties.$exception_values, 1) AS value`
const FROM = 'FROM events WHERE $session_id = {session} AND event NOT IN {left_out}'

/** One query for both sides, so that they fit together. */
const SQL = `SELECT * FROM (
  SELECT * FROM (
    SELECT ${COLUMNS} ${FROM} AND timestamp <= toDateTime({at}) AND timestamp > toDateTime({at}) - INTERVAL 1 DAY
    ORDER BY timestamp DESC LIMIT ${BEFORE}
  ) UNION ALL SELECT * FROM (
    SELECT ${COLUMNS} ${FROM} AND timestamp > toDateTime({at}) AND timestamp < toDateTime({at}) + INTERVAL 1 HOUR
    ORDER BY timestamp LIMIT ${AFTER}
  )
) LIMIT ${BEFORE + AFTER}`

const text = (value: unknown): string => (typeof value === 'string' ? value : typeof value === 'number' ? String(value) : '')

/** What apps noted themselves on the way to the error. Anything can be missing. */
export function readSteps(event: Pick<IssueEvent, 'uuid' | 'properties'>): Entry[] {
  const steps = event.properties.$exception_steps
  if (!Array.isArray(steps)) return []
  return steps.flatMap((step: unknown, index): Entry[] => {
    if (typeof step !== 'object' || step === null) return []
    const { $message: message, $timestamp: time, $type: type, $level: level } = step as Record<string, unknown>
    const at = typeof time === 'number' ? time : Date.parse(text(time))
    if (text(message) === '' || Number.isNaN(at)) return []
    return [{ id: `${event.uuid} ${index}`, kind: 'step', at, title: text(message), detail: [text(type), text(level)].filter(Boolean).join(' · ') }]
  })
}

function readRow([uuid, event, timestamp, url, screen, type, value]: Row): Entry {
  const at = Date.parse(timestamp)
  if (event === '$exception') return { id: uuid, kind: 'exception', at, title: type || 'Exception', detail: value ?? '' }
  if (event === '$pageview' || event === '$screen') {
    return { id: uuid, kind: 'page', at, title: eventLabel(event), detail: (event === '$screen' ? screen : url) ?? '' }
  }
  return { id: uuid, kind: 'event', at, title: eventLabel(event), detail: '' }
}

function distance(milliseconds: number): string {
  const seconds = Math.round(Math.abs(milliseconds) / 1000)
  const parts = [Math.floor(seconds / 3600), Math.floor((seconds % 3600) / 60), seconds % 60]
  const [hours = 0, minutes = 0, rest = 0] = parts
  const shown = hours > 0 ? `${hours}h ${minutes}m` : minutes > 0 ? `${minutes}m ${rest}s` : `${rest}s`
  return `${milliseconds < 0 ? '−' : '+'}${shown}`
}

interface TimelineProps {
  event: IssueEvent
  /** Plays the recording from this time. Missing if there is none. */
  onTime?: ((at: string) => void) | undefined
}

/** What happened in the session around the exception. */
export function Timeline({ event, onTime }: TimelineProps) {
  const { team } = useCurrentProject()
  const [off, setOff] = useState<readonly Kind[]>([])
  const run = useQueryRun<Row[]>(
    team.id,
    event.session_id
      ? {
          query: {
            kind: 'HogQLQuery',
            query: SQL,
            values: { session: event.session_id, at: event.timestamp, left_out: LEFT_OUT },
          },
        }
      : null,
  )
  const steps = readSteps(event)
  if (!event.session_id && steps.length === 0) {
    return (
      <EmptyState title="No session">
        This exception came without a session ID, so nothing says what happened before it. Browsers send one by themselves; servers
        have to send it along.
      </EmptyState>
    )
  }
  const now = Date.parse(event.timestamp)
  const show = (rows: readonly Row[]) => {
    const entries = [...steps, ...rows.map(readRow)].sort((a, b) => a.at - b.at)
    const counts = (kind: Kind) => entries.filter((entry) => entry.kind === kind).length
    const visible = entries.filter(({ kind, id }) => id === event.uuid || !off.includes(kind))
    return (
      <>
        <div role="group" aria-label="Kinds of entries" className="flex flex-wrap items-center gap-1 border-b border-line px-3 py-1.5">
          {(Object.keys(KINDS) as Kind[]).map((kind) => {
            const { label, icon: Icon } = KINDS[kind]
            const isOn = !off.includes(kind)
            return (
              <Button
                key={kind}
                size="sm"
                variant={isOn ? 'secondary' : 'ghost'}
                aria-pressed={isOn}
                icon={<Icon size={14} aria-hidden />}
                onClick={() => setOff(isOn ? [...off, kind] : off.filter((one) => one !== kind))}
              >
                {label}
                <span className="text-muted tabular-nums">{counts(kind)}</span>
              </Button>
            )
          })}
        </div>
        <ol aria-label="Timeline">
          {visible.map((entry) => {
            const { icon: Icon, label } = KINDS[entry.kind]
            const isThis = entry.id === event.uuid
            const time = (
              <span className="w-16 shrink-0 text-right font-mono text-xs tabular-nums">{isThis ? 'Here' : distance(entry.at - now)}</span>
            )
            return (
              <li
                key={entry.id}
                aria-current={isThis || undefined}
                className={cx('flex items-start gap-3 border-b border-line px-3 py-1.5 last:border-b-0', isThis && 'bg-danger-soft')}
              >
                {onTime ? (
                  <button
                    type="button"
                    title={`Play the recording from ${formatDateTime(new Date(entry.at), team.timezone)}`}
                    onClick={() => onTime(new Date(entry.at).toISOString())}
                    className="rounded-sm text-accent hover:underline"
                  >
                    {time}
                  </button>
                ) : (
                  <span title={formatDateTime(new Date(entry.at), team.timezone)}>{time}</span>
                )}
                <Icon size={14} className={cx('mt-0.5 shrink-0', entry.kind === 'exception' ? 'text-danger' : 'text-muted')} aria-label={label} />
                <span className="min-w-0 flex-1 wrap-anywhere">
                  <span className="font-medium">{entry.title}</span>{' '}
                  {entry.detail && <span className="text-muted">{entry.detail}</span>}
                </span>
              </li>
            )
          })}
        </ol>
        {rows.filter((row) => Date.parse(row[2]) <= now).length >= BEFORE && <p className="px-3 py-2 text-xs text-muted">Only the last {plural(BEFORE, 'entry', 'entries')} before the exception are shown.</p>}
      </>
    )
  }
  if (!event.session_id) return show([])
  return <QueryView run={run}>{({ results }) => show(results)}</QueryView>
}
