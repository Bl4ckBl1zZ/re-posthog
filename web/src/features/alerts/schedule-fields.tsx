import { Moon, Plus, Trash2 } from 'lucide-react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Field, TextField } from '@/components/field'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'
import { formatDateTime } from '@/lib/format'

import { type Alert, INTERVALS } from './api'
import type { InsightFacts } from './insight-facts'
import { type AlertValues, canCheckOngoing, canDelay, MAX_QUIET, quietParts, quietProblem, usualWindow } from './values'

interface ScheduleProps {
  alert: Alert | null
  values: AlertValues
  facts: InsightFacts
  edit: (next: Partial<AlertValues>) => void
  /** Whether when it runs is as it was saved, so that the next check is still the known one. */
  isUnchanged: boolean
}

const NIGHT = { start: '22:00', end: '07:00' }
const minuteOf = (time: string) => String(Number(time.split(':')[1] ?? 0) || 0)

/** How often it runs, and when it does not. */
export function ScheduleFields({ alert, values, facts, edit, isUnchanged }: ScheduleProps) {
  const { team } = useCurrentProject()
  const { interval, time } = values
  const isDaily = !['real_time', 'every_15_minutes', 'hourly'].includes(interval)
  const canSkipWeekend = !['weekly', 'monthly'].includes(interval)
  const next = alert?.enabled && isUnchanged ? alert.next_check_at : null
  return (
    <div className="flex flex-col gap-5">
      <div className="grid items-start gap-4 sm:grid-cols-2">
        <Field label="Run alert" name="calculation_interval">
          <Select
            options={INTERVALS.map(({ value, label }) => ({ value, label }))}
            value={interval}
            onChange={(chosen) =>
              edit({
                interval: chosen,
                // Another length of the periods needs another number of them, unless somebody has chosen one.
                ...(values.window === String(usualWindow(interval)) && { window: String(usualWindow(chosen)) }),
                // A minute of the hour means something else than a time of the day.
                ...(['daily', 'weekly', 'monthly'].includes(chosen) !== isDaily && { time: '' }),
              })
            }
          />
        </Field>
        {interval === 'hourly' && (
          <TextField
            label="At minute"
            name="schedule_start_time"
            type="number"
            min={0}
            max={59}
            placeholder="Any"
            hint="Of the hour, 0 to 59."
            value={time === '' ? '' : minuteOf(time)}
            onValueChange={(minute) => edit({ time: minute === '' ? '' : `00:${minute.slice(-2).padStart(2, '0')}` })}
          />
        )}
        {isDaily && (
          <TextField
            label="At"
            name="schedule_start_time"
            type="time"
            hint={`Optional, in the time zone of the project (${team.timezone}).`}
            value={time}
            onValueChange={(chosen) => edit({ time: chosen })}
          />
        )}
      </div>
      <p className="text-muted">
        {next
          ? `Next planned evaluation: ${formatDateTime(next, team.timezone)} (${team.timezone}).`
          : alert || time !== ''
            ? 'The next evaluation is planned when you save.'
            : 'The first evaluation runs right after you create it.'}
      </p>
      <QuietHours values={values} edit={edit} timezone={team.timezone} />
      <section aria-label="Advanced options" className="flex flex-col gap-4">
        <h3 className="font-semibold">Advanced options</h3>
        {facts.isOverTime && (
          <>
            <Switch
              label="Check the ongoing period"
              hint={
                facts.leavesOutCurrent
                  ? 'The insight leaves out the period that is not over yet.'
                  : 'Fires before the period is over. Works with anomalies and an upper limit, as the value still grows.'
              }
              checked={values.ongoing && canCheckOngoing(values, facts)}
              disabled={!canCheckOngoing(values, facts)}
              onChange={(ongoing) => edit({ ongoing })}
            />
            {canDelay(values, facts) && (
              <TextField
                label="Evaluation delay"
                name="evaluation_delay_intervals"
                type="number"
                min={0}
                max={100}
                hint={`Complete periods (${facts.interval}) to leave out, for data that comes late.`}
                value={values.delay}
                onValueChange={(delay) => edit({ delay })}
              />
            )}
          </>
        )}
        {canSkipWeekend && (
          <Switch label="Skip weekends" hint="No checks on Saturday and Sunday." checked={values.skipWeekend} onChange={(skipWeekend) => edit({ skipWeekend })} />
        )}
        <Switch
          label="Tell only once"
          hint="Else every check that fires sends a message. The next one comes when it fires again after it has ended."
          checked={values.once}
          onChange={(once) => edit({ once })}
        />
        <Switch
          label="Tell when it ends"
          hint="One more message when the value is back to normal."
          checked={values.tellEnd}
          onChange={(tellEnd) => edit({ tellEnd })}
        />
      </section>
    </div>
  )
}

function QuietHours({ values: { quiet }, edit, timezone }: Pick<ScheduleProps, 'values' | 'edit'> & { timezone: string }) {
  const problem = quietProblem(quiet)
  const change = (index: number, next: Partial<(typeof quiet)[number]>) =>
    edit({ quiet: quiet.map((one, at) => (at === index ? { ...one, ...next } : one)) })
  const add = (one: (typeof quiet)[number]) => edit({ quiet: [...quiet, one] })
  const hasNight = quiet.some(({ start, end }) => start === NIGHT.start && end === NIGHT.end)
  return (
    <section aria-label="Quiet hours" className="flex flex-col gap-3">
      <Switch
        label="Quiet hours"
        hint={`No checks at these times of the day, in ${timezone}.`}
        checked={quiet.length > 0}
        onChange={(on) => edit({ quiet: on ? [NIGHT] : [] })}
      />
      {quiet.length > 0 && (
        <>
          <div aria-hidden className="flex flex-col gap-1">
            <div className="relative h-3 overflow-hidden rounded-sm bg-success-soft">
              {quietParts(quiet).map(({ from, to }) => (
                <div
                  key={`${from}-${to}`}
                  className="absolute inset-y-0 bg-muted"
                  style={{ left: `${from * 100}%`, width: `${(to - from) * 100}%` }}
                />
              ))}
            </div>
            <div className="flex justify-between text-xs text-muted">
              {['00:00', '06:00', '12:00', '18:00', '24:00'].map((time) => (
                <span key={time}>{time}</span>
              ))}
            </div>
          </div>
          {quiet.map(({ start, end }, index) => (
            <div key={index} role="group" aria-label={`Quiet period ${index + 1}`} className="flex flex-wrap items-end gap-2">
              <TextField label="From" type="time" required value={start} onValueChange={(next) => change(index, { start: next })} />
              <TextField label="Until" type="time" required value={end} onValueChange={(next) => change(index, { end: next })} />
              <IconButton
                label={`Remove quiet period ${index + 1}`}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => edit({ quiet: quiet.filter((_, at) => at !== index) })}
              />
              {problem?.index === index && <p className="w-full text-xs text-danger">{problem.message}</p>}
            </div>
          ))}
          {problem?.index === null && <p className="text-xs text-danger">{problem.message}</p>}
          <div className="flex flex-wrap gap-2">
            <Button
              size="sm"
              icon={<Plus size={14} aria-hidden />}
              disabled={quiet.length >= MAX_QUIET}
              onClick={() => add({ start: '12:00', end: '13:00' })}
            >
              Add period
            </Button>
            {!hasNight && (
              <Button size="sm" icon={<Moon size={14} aria-hidden />} disabled={quiet.length >= MAX_QUIET} onClick={() => add(NIGHT)}>
                Overnight (22:00 – 07:00)
              </Button>
            )}
          </div>
        </>
      )}
    </section>
  )
}
