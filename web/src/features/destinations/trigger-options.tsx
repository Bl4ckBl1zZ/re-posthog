import { Field } from '@/components/field'
import { Select } from '@/components/select'
import { formatNumber } from '@/lib/format'

import type { Masking } from './api'

const KINDS = [
  { value: 'always', label: 'Run every time' },
  { value: 'all', label: 'Run once per interval' },
  { value: 'person', label: 'Run once per person per interval' },
  { value: 'person_event', label: 'Run once per person per event name per interval' },
  { value: 'person_day', label: 'Run once per person per day (UTC)' },
  { value: 'person_event_day', label: 'Run once per person per event name per day (UTC)' },
] as const
type Kind = (typeof KINDS)[number]['value']

const SECONDS = [
  [300, '5 minutes'],
  [900, '15 minutes'],
  [1800, '30 minutes'],
  [3600, '1 hour'],
  [7200, '2 hours'],
  [14_400, '4 hours'],
  [28_800, '8 hours'],
  [43_200, '12 hours'],
  [86_400, '24 hours'],
] as const

/** PostHog's choices. */
const EVENTS = [1000, 10_000, 100_000, 1_000_000]

function kindOf(masking: Masking | null): Kind {
  if (!masking) return 'always'
  if (masking.seconds !== null || masking.by === 'all') return masking.by
  return `${masking.by}_day`
}

function maskingOf(kind: Kind, before: Masking | null): Masking | null {
  if (kind === 'always') return null
  if (kind === 'person_day') return { by: 'person', seconds: null }
  if (kind === 'person_event_day') return { by: 'person_event', seconds: null }
  return { by: kind, seconds: before?.seconds ?? 1800, ...(before?.events != null && { events: before.events }) }
}

/** For events that come much more often than anybody wants a message. */
export function TriggerOptions({ masking, onChange }: { masking: Masking | null; onChange: (masking: Masking | null) => void }) {
  const kind = kindOf(masking)
  const seconds = masking?.seconds ?? null
  // Those that came from elsewhere can have a time of their own.
  const times = SECONDS.map(([value, label]) => ({ value: String(value), label }))
  const options = seconds === null || times.some(({ value }) => value === String(seconds)) ? times : [...times, { value: String(seconds), label: `${seconds} seconds` }]
  const most = masking?.events ?? null
  const counts = most === null || EVENTS.includes(most) ? EVENTS : [...EVENTS, most].sort((a, b) => a - b)
  return (
    <div className="flex flex-col gap-3">
      <Field label="Trigger options" name="masking" hint={masking ? 'The first event is sent. The others in this time are left out, not sent later.' : undefined}>
        <Select options={KINDS} value={kind} onChange={(next) => onChange(maskingOf(next, masking))} />
      </Field>
      {masking && seconds !== null && (
        <>
          <Field label="Interval" name="masking_seconds">
            <Select options={options} value={String(seconds)} onChange={(next) => onChange({ ...masking, seconds: Number(next) })} />
          </Field>
          <Field
            label="Or until"
            name="masking_events"
            hint={most === null ? undefined : `After ${formatNumber(most)} events the next one is sent, also if the interval is not over.`}
          >
            <Select
              options={[{ value: 'none', label: 'Not set' }, ...counts.map((count) => ({ value: String(count), label: `${formatNumber(count)} events` }))]}
              value={String(most ?? 'none')}
              onChange={(next) => onChange({ by: masking.by, seconds, ...(next !== 'none' && { events: Number(next) }) })}
            />
          </Field>
        </>
      )}
    </div>
  )
}
