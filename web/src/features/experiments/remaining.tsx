import type { ReactNode } from 'react'

import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'
import { plural } from '@/lib/format'

import type { Experiment } from './api'

const DAY = 86_400_000

type Dates = Pick<Experiment, 'start_date' | 'end_date'>

/** Whole days that it has run, or `null` for a draft. */
export function daysRun({ start_date: start, end_date: end }: Dates, now = Date.now()): number | null {
  if (start === null) return null
  return Math.max(0, Math.floor(((end === null ? now : Date.parse(end)) - Date.parse(start)) / DAY))
}

/** Days until the plan is reached, `0` once it is, and `null` without a plan. */
export function daysLeft(experiment: Dates & Pick<Experiment, 'running_time_calculation'>, now = Date.now()): number | null {
  const planned = experiment.running_time_calculation.recommended_running_time
  if (typeof planned !== 'number' || planned < 0) return null
  return Math.max(0, Math.ceil(planned - (daysRun(experiment, now) ?? 0)))
}

export function durationText(experiment: Dates): string {
  const days = daysRun(experiment)
  return days === null ? '—' : plural(days, 'day')
}

/** How much of the plan is done, as a bar with the days that are left. */
export function remainingText(experiment: Dates & Pick<Experiment, 'running_time_calculation'>): ReactNode {
  const left = daysLeft(experiment)
  const run = daysRun(experiment) ?? 0
  const share = left === null ? 0 : left === 0 ? 100 : (run / (run + left)) * 100
  const text =
    left === null
      ? 'Remaining time is there once the running time was estimated'
      : left === 0
        ? 'Recommended running time reached'
        : `~${plural(left, 'day')} remaining`
  return (
    <Tooltip content={text}>
      <span
        tabIndex={0}
        role="img"
        aria-label={text}
        className="block h-1.5 w-20 overflow-hidden rounded-full bg-sunken"
      >
        <span className={cx('block h-full rounded-full', left === 0 ? 'bg-success' : 'bg-accent')} style={{ width: `${share}%` }} />
      </span>
    </Tooltip>
  )
}
