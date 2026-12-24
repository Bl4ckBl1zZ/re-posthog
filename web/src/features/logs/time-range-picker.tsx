import { Calendar, ZoomIn, ZoomOut } from 'lucide-react'
import { type FormEvent, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Field, Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { POPUP_ITEM } from '@/components/popup'
import { Select } from '@/components/select'
import { cx } from '@/lib/cx'
import { type DateRange, type DateUnit, DATE_UNITS, parseRolling } from '@/lib/date-range'
import { fromLocalInput, toLocalInput } from '@/lib/zoned'

import { useStored } from './stored'
import { describeRange, QUICK, readTime, zoom } from './time-range'
import { TimeZoneChoice, useTimeZone } from './time-zone'

const isRanges = (value: unknown): value is DateRange[] =>
  Array.isArray(value) && value.every((item: unknown) => typeof item === 'object' && item !== null && 'date_from' in item && 'date_to' in item)
const NONE: DateRange[] = []
const UNITS = (['M', 'h', 'd'] as const).map((value) => ({ value, label: `${DATE_UNITS[value]}s` }))

/** Buttons to look at twice or half the time, with the choice of the time between them. */
export function TimeRangePicker({ value, onChange }: { value: DateRange; onChange: (value: DateRange) => void }) {
  const [open, setOpen] = useState(false)
  const [timeZone] = useTimeZone()
  const [recent, setRecent] = useStored('ranges', NONE, isRanges)
  const pick = (range: DateRange) => {
    onChange(range)
    setOpen(false)
    // The list has the usual ones already.
    if (range.date_to === null && QUICK.some(({ date_from }) => date_from === range.date_from)) return
    const isOther = (one: DateRange) => one.date_from !== range.date_from || one.date_to !== range.date_to
    setRecent([range, ...recent.filter(isOther)].slice(0, 5))
  }
  const text = describeRange(value, timeZone)
  return (
    <div className="flex items-center gap-px">
      <IconButton
        variant="secondary"
        label="Zoom out"
        icon={<ZoomOut size={14} aria-hidden />}
        onClick={() => onChange(zoom(value, 2))}
      />
      <Popover
        label="Date range"
        align="end"
        open={open}
        onOpenChange={setOpen}
        trigger={
          <Button icon={<Calendar size={14} className="text-muted" aria-hidden />} aria-label={`Date range: ${text}`}>
            {text}
          </Button>
        }
      >
        <div className="flex flex-col-reverse sm:flex-row">
          <Exact key={JSON.stringify([value, timeZone])} value={value} recent={recent} onPick={pick} />
          <Quick value={value} onPick={pick} />
        </div>
      </Popover>
      <IconButton
        variant="secondary"
        label="Zoom in"
        icon={<ZoomIn size={14} aria-hidden />}
        onClick={() => onChange(zoom(value, 0.5))}
      />
    </div>
  )
}

function Exact({ value, recent, onPick }: { value: DateRange; recent: DateRange[]; onPick: (value: DateRange) => void }) {
  const [timeZone] = useTimeZone()
  const { team } = useCurrentProject()
  const show = (time: string | null) => {
    if (time === null) return 'now'
    const isTime = time.includes('T') && !Number.isNaN(Date.parse(time))
    return isTime ? toLocalInput(time, timeZone).replace('T', ' ') : time
  }
  const [from, setFrom] = useState(show(value.date_from))
  const [to, setTo] = useState(show(value.date_to))
  const [errors, setErrors] = useState<{ from?: string; to?: string }>({})
  const submit = (event: FormEvent) => {
    event.preventDefault()
    event.stopPropagation()
    const read = (text: string) => readTime(text, (local) => fromLocalInput(local, timeZone))
    const [start, end] = [read(from), read(to)]
    const wrong = 'Write -30M, -2h or 2026-12-24 14:03.'
    const isBackwards = !!start && !!end && start.includes('T') && end.includes('T') && start >= end
    const next = {
      ...((start === undefined || start === null) && { from: wrong }),
      ...(end === undefined && { to: wrong }),
      ...(isBackwards && { to: 'The end is before the start.' }),
    }
    setErrors(next)
    if (Object.keys(next).length === 0 && start && end !== undefined) onPick({ date_from: start, date_to: end })
  }
  return (
    <form onSubmit={submit} className="flex w-72 flex-col gap-3 border-line p-3 max-sm:border-t sm:border-r">
      <h3 className="font-semibold">Custom range</h3>
      <Field label="From" error={errors.from}>
        <Input value={from} onValueChange={setFrom} placeholder="-1h or 2026-12-24 14:03" autoComplete="off" />
      </Field>
      <Field label="To" error={errors.to}>
        <Input value={to} onValueChange={setTo} placeholder="now" autoComplete="off" />
      </Field>
      <Button type="submit" variant="primary">
        Apply
      </Button>
      {recent.length > 0 && (
        <div>
          <h3 className="pb-1 text-xs font-medium text-muted">Recent</h3>
          {recent.map((range) => (
            <button
              key={`${range.date_from}:${range.date_to}`}
              type="button"
              className={cx(POPUP_ITEM, 'hover:bg-sunken')}
              onClick={() => onPick(range)}
            >
              {describeRange(range, timeZone)}
            </button>
          ))}
        </div>
      )}
      <TimeZoneChoice projectZone={team.timezone} />
    </form>
  )
}

function Quick({ value, onPick }: { value: DateRange; onPick: (value: DateRange) => void }) {
  const rolling = value.date_to === null ? parseRolling(value.date_from) : null
  const [count, setCount] = useState(String(rolling?.count ?? 1))
  const known = UNITS.find((unit) => unit.value === rolling?.unit)?.value
  const [unit, setUnit] = useState<Extract<DateUnit, 'M' | 'h' | 'd'>>(known ?? 'h')
  const isReady = /^[1-9]\d{0,4}$/.test(count)
  return (
    <div className="w-full p-1 sm:w-56">
      <h3 className="px-2 pt-2 pb-1 text-xs font-medium text-muted">In the last</h3>
      {QUICK.map(({ label, date_from }) => {
        const active = value.date_to === null && value.date_from === date_from
        return (
          <button
            key={label}
            type="button"
            aria-pressed={active}
            className={cx(POPUP_ITEM, 'hover:bg-sunken', active && 'bg-accent-soft font-medium text-accent')}
            onClick={() => onPick({ date_from, date_to: null })}
          >
            {label}
          </button>
        )
      })}
      <form
        className="flex items-center gap-1 px-2 py-2"
        onSubmit={(event) => {
          event.preventDefault()
          event.stopPropagation()
          if (isReady) onPick({ date_from: `-${count}${unit}`, date_to: null })
        }}
      >
        <div className="w-14 shrink-0">
          <Input aria-label="Number" inputMode="numeric" value={count} onValueChange={setCount} />
        </div>
        <Select aria-label="Unit" options={UNITS} value={unit} onChange={setUnit} />
        <Button type="submit" size="sm" disabled={!isReady}>
          Set
        </Button>
      </form>
    </div>
  )
}
