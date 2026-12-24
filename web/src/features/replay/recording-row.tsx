import { Keyboard, MousePointerClick, Radio, TriangleAlert } from 'lucide-react'
import type { ReactNode } from 'react'

import { Badge } from '@/components/badge'
import { PickBox } from '@/components/switch'
import { cx } from '@/lib/cx'
import { formatDateTime, formatNumber, formatRelative, plural } from '@/lib/format'

import type { Recording, SessionProperties } from './api'
import { type Fact, Facts } from './device'
import type { Order } from './filters'
import { formatClock, shortUrl } from './format'
import { usePreferences } from './preferences'

export const nameOf = (recording: Pick<Recording, 'person_name' | 'distinct_id'>) => recording.person_name || recording.distinct_id

/** What the list is sorted by, at the right of each row. */
export function measure(recording: Recording, order: Order): { text: string; label: string } {
  switch (order) {
    case 'active_seconds':
      return { text: formatClock(recording.active_seconds), label: 'Active time' }
    case 'click_count':
      return { text: formatNumber(recording.click_count), label: 'Clicks' }
    case 'keypress_count':
      return { text: formatNumber(recording.keypress_count), label: 'Keys' }
    case 'console_error_count':
      return { text: formatNumber(recording.console_error_count), label: 'Errors' }
    case 'activity_score':
      return { text: `${Math.round(recording.activity_score ?? 0)} %`, label: 'Activity' }
    default:
      return { text: formatClock(recording.recording_duration), label: 'Duration' }
  }
}

interface RowProps {
  recording: Recording
  properties: SessionProperties | undefined
  order: Order
  isOpen: boolean
  isNext: boolean
  onOpen: () => void
  /** With it, the row has a box to tick. */
  picked?: boolean | undefined
  onPick?: ((isRange: boolean) => void) | undefined
  onFact?: ((fact: Fact, value: string) => void) | undefined
}

/** One recording in the list next to the player. */
export function RecordingRow({ recording, properties, order, isOpen, isNext, onOpen, picked, onPick, onFact }: RowProps) {
  const { listClock } = usePreferences()
  const name = nameOf(recording)
  const { viewed = false, viewers = [], start_time: start } = recording
  const zone = listClock === 'utc' ? 'UTC' : properties?.$timezone === undefined ? undefined : String(properties.$timezone)
  const { text, label } = measure(recording, order)
  return (
    <li
      aria-current={isOpen ? 'true' : undefined}
      className={cx('relative flex items-start gap-2 border-b border-line px-2 py-1.5 last:border-b-0', isOpen ? 'bg-accent-soft' : 'hover:bg-sunken/60')}
      onClickCapture={(event) => {
        // With Shift, all from the last one that was ticked.
        if (!onPick || !event.shiftKey) return
        event.preventDefault()
        event.stopPropagation()
        onPick(true)
      }}
    >
      {onPick && (
        <span className="mt-1.5">
          <PickBox label={`Select the recording of ${name}`} checked={picked === true} onChange={() => onPick(false)} />
        </span>
      )}
      <div className="@container flex min-w-0 flex-1 flex-col gap-0.5">
        <div className="flex items-center gap-1.5">
          <button
            type="button"
            onClick={onOpen}
            title={name}
            className={cx('min-w-0 truncate rounded-sm text-left after:absolute after:inset-0', viewed ? 'font-normal' : 'font-semibold')}
          >
            {name}
          </button>
          {isNext && <Badge tone="info">Up next</Badge>}
          <span className="flex-1" />
          <span className="shrink-0 text-xs text-muted">{listClock === 'relative' ? <time dateTime={start} title={formatDateTime(start)}>{formatRelative(start)}</time> : formatDateTime(start, safeZone(zone))}</span>
        </div>
        <div className="flex items-center gap-2 text-xs text-muted tabular-nums">
          <Facts properties={properties} recording={recording} onFilter={onFact} />
          <Figure icon={<MousePointerClick size={12} aria-hidden />} label={plural(recording.click_count, 'click')} value={recording.click_count} unit="clicks" />
          <Figure icon={<Keyboard size={12} aria-hidden />} label={plural(recording.keypress_count, 'key')} value={recording.keypress_count} unit="keys" />
          {recording.console_error_count > 0 && (
            <span className="text-danger">
              <Figure icon={<TriangleAlert size={12} aria-hidden />} label={plural(recording.console_error_count, 'console error')} value={recording.console_error_count} />
            </span>
          )}
          <span className="flex-1" />
          <span className="shrink-0 font-medium text-text" title={label}>
            <span className="sr-only">{label}: </span>
            {text}
          </span>
        </div>
        <span className="truncate text-xs text-muted" title={recording.start_url ?? undefined}>
          {shortUrl(recording.start_url)}
        </span>
      </div>
      <span className="mt-1 flex w-3 shrink-0 flex-col items-center gap-1.5">
        {recording.ongoing && (
          <span title="This session is going on" className="text-success">
            <Radio size={12} aria-hidden />
            <span className="sr-only">Live</span>
          </span>
        )}
        {!viewed && (
          <span
            title={viewers.length > 0 ? `You have not watched it. ${viewers.join(', ')} ${viewers.length === 1 ? 'has' : 'have'}` : 'Nobody has watched it'}
            className={cx('relative z-1 mt-0.5 size-2 rounded-full', viewers.length > 0 ? 'bg-warning' : 'bg-danger')}
          >
            <span className="sr-only">Not watched</span>
          </span>
        )}
      </span>
    </li>
  )
}

function Figure({ icon, label, value, unit }: { icon: ReactNode; label: string; value: number; unit?: string }) {
  return (
    <span className="inline-flex shrink-0 items-center gap-0.5" title={label}>
      {icon}
      <span aria-hidden>{formatNumber(value)}</span>
      {unit && (
        <span aria-hidden className="hidden @min-[36rem]:inline">
          {unit}
        </span>
      )}
      <span className="sr-only">{label}</span>
    </span>
  )
}

/** Zones come from the recorded devices, and can be nonsense. */
function safeZone(zone: string | undefined): string | undefined {
  try {
    new Intl.DateTimeFormat('en', { timeZone: zone })
    return zone
  } catch {
    return undefined
  }
}
