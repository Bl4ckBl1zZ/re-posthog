import { Calendar as CalendarIcon, Minus, Plus, X } from 'lucide-react'
import { useState } from 'react'

import { cx } from '@/lib/cx'
import {
  addDays,
  DATE_PRESETS,
  DATE_UNITS,
  type DateRange,
  type DateUnit,
  daysOfRange,
  describeDateRange,
  isAbsoluteDate,
  parseRolling,
  resolveDay,
  timeOf,
  todayOfProject,
} from '@/lib/date-range'
import { useIsPhone } from '@/lib/use-phone'

import { Button, type ButtonSize, IconButton } from './button'
import { Calendar } from './calendar'
import { Field, Input } from './field'
import { Popover } from './popover'
import { POPUP_ITEM } from './popup'
import { Select } from './select'
import { Switch } from './switch'

const UNIT_OPTIONS = (Object.keys(DATE_UNITS) as DateUnit[]).map((value) => ({
  value,
  label: `${DATE_UNITS[value]}s`,
}))

interface DateRangePickerProps {
  value: DateRange
  onChange: (value: DateRange) => void
  label?: string
  /** What it says while neither date is set. */
  placeholder?: string
  /** Offers the time of day for fixed dates: `2026-12-01T14:30:00`, in the time zone of the project. */
  withTime?: boolean
  /** Offers the exact range, and puts it into `explicitDate`. Only for queries that know it. */
  withExact?: boolean
  size?: ButtonSize
}

/** Picks a range in PostHog's format. Dates are in the time zone of the project. */
export function DateRangePicker({ value, onChange, label = 'Date range', placeholder, withTime = true, withExact = false, size = 'md' }: DateRangePickerProps) {
  const [open, setOpen] = useState(false)
  const [view, setView] = useState<'list' | 'since' | 'range'>('list')
  const change = (next: boolean) => {
    setOpen(next)
    if (next) setView('list')
  }
  const pick = ({ date_from, date_to, explicitDate = value.explicitDate ?? false }: DateRange) => {
    onChange({ date_from, date_to, ...(withExact && { explicitDate }) })
    setOpen(false)
  }
  const isUnset = value.date_from === null && value.date_to === null
  const text = isUnset && placeholder !== undefined ? placeholder : describeDateRange(value)
  return (
    <Popover
      label={label}
      open={open}
      onOpenChange={change}
      trigger={
        <Button size={size} icon={<CalendarIcon size={14} className="text-muted" aria-hidden />} aria-label={`${label}: ${text}`} title={daysOfRange(value)}>
          {text}
        </Button>
      }
    >
      {view === 'list' ? (
        <List value={value} onPick={pick} onView={setView} {...(withExact && { onExact: (explicitDate: boolean) => onChange({ ...value, explicitDate }) })} />
      ) : (
        <Fixed isRange={view === 'range'} value={value} withTime={withTime} onPick={pick} onBack={() => setView('list')} />
      )}
    </Popover>
  )
}

interface ListProps {
  value: DateRange
  onPick: (range: DateRange) => void
  onView: (view: 'since' | 'range') => void
  onExact?: (exact: boolean) => void
}

const row = (active: boolean) => cx(POPUP_ITEM, 'hover:bg-sunken', active && 'bg-accent-soft font-medium text-accent')

function List({ value, onPick, onView, onExact }: ListProps) {
  const isPreset = (preset: DateRange) => preset.date_from === value.date_from && preset.date_to === value.date_to
  const isFixed = isAbsoluteDate(value.date_from)
  return (
    <div className="flex w-64 flex-col">
      <div className="flex flex-col gap-px p-1">
        {DATE_PRESETS.filter((preset) => !preset.isRare || isPreset(preset)).map((preset) => (
          <button
            key={preset.label}
            type="button"
            aria-pressed={isPreset(preset)}
            title={daysOfRange(preset)}
            onClick={() => onPick({ date_from: preset.date_from, date_to: preset.date_to })}
            className={row(isPreset(preset))}
          >
            {preset.label}
          </button>
        ))}
        <Rolling value={value} onPick={onPick} />
      </div>
      <div className="flex flex-col gap-px border-t border-line p-1">
        <button type="button" aria-pressed={isFixed && value.date_to === null} onClick={() => onView('since')} className={row(isFixed && value.date_to === null)}>
          From custom date until now…
        </button>
        <button type="button" aria-pressed={isFixed && value.date_to !== null} onClick={() => onView('range')} className={row(isFixed && value.date_to !== null)}>
          Custom fixed date range…
        </button>
        {onExact && (
          <div className="mt-1 border-t border-line px-2 pt-2 pb-1">
            <Switch
              label="Exact time range"
              hint="On: counts from the very time. Off: whole days, from their start to their end."
              checked={value.explicitDate ?? false}
              onChange={onExact}
            />
          </div>
        )}
      </div>
    </div>
  )
}

/** "In the last 30 days", with any number and unit. */
function Rolling({ value, onPick }: Pick<ListProps, 'value' | 'onPick'>) {
  const current = value.date_to === null ? parseRolling(value.date_from) : null
  const isActive = current !== null && !DATE_PRESETS.some((preset) => preset.date_from === value.date_from && preset.date_to === null)
  const [count, setCount] = useState(String(current?.count ?? 3))
  const [unit, setUnit] = useState<DateUnit>(current?.unit ?? 'd')
  const valid = /^[1-9]\d{0,3}$/.test(count)
  const step = (by: number) => setCount(String(Math.min(9999, Math.max(1, (Number(count) || 0) + by))))
  return (
    <form
      className={cx('flex min-h-8 items-center gap-1 rounded-sm pr-1', isActive && 'bg-accent-soft')}
      onSubmit={(event) => {
        event.preventDefault()
        // A picker can stand in a form of its own.
        event.stopPropagation()
        if (valid) onPick({ date_from: `-${count}${unit}`, date_to: null })
      }}
    >
      <button type="submit" disabled={!valid} className={cx('min-h-8 flex-1 rounded-sm px-2 text-left whitespace-nowrap not-disabled:hover:bg-sunken', isActive && 'font-medium text-accent')}>
        In the last
      </button>
      <span className="flex h-7 items-center rounded-md border border-control bg-surface">
        <button type="button" aria-label="One less" onClick={() => step(-1)} className="flex h-full items-center px-1 text-muted hover:text-text">
          <Minus size={12} aria-hidden />
        </button>
        <input
          aria-label="Amount"
          inputMode="numeric"
          value={count}
          aria-invalid={!valid || undefined}
          onChange={(event) => setCount(event.target.value)}
          className="w-8 bg-transparent text-center outline-none pointer-coarse:text-[1rem]"
        />
        <button type="button" aria-label="One more" onClick={() => step(1)} className="flex h-full items-center px-1 text-muted hover:text-text">
          <Plus size={12} aria-hidden />
        </button>
      </span>
      <Select aria-label="Unit" inline options={UNIT_OPTIONS} value={unit} onChange={setUnit} />
    </form>
  )
}

interface FixedProps {
  isRange: boolean
  value: DateRange
  withTime: boolean
  onPick: (range: DateRange) => void
  onBack: () => void
}

function Fixed({ isRange, value, withTime, onPick, onBack }: FixedProps) {
  const isPhone = useIsPhone()
  // Begins with the days of what is shown now, such as those of the last week.
  const [from, setFrom] = useState(() => resolveDay(value.date_from) ?? addDays(todayOfProject(), -7))
  const [to, setTo] = useState(() => resolveDay(value.date_to) ?? todayOfProject())
  const [times, setTimes] = useState({ from: timeOf(value.date_from) ?? '00:00', to: timeOf(value.date_to) ?? '23:59' })
  const [hasTime, setHasTime] = useState(withTime && (timeOf(value.date_from) !== undefined || timeOf(value.date_to) !== undefined))
  /** The first click on a day is the start, the second one the end. */
  const [isSecond, setSecond] = useState(false)
  const moment = (day: string, time: string) => (hasTime ? `${day}T${time}:00` : day)
  const isEmpty = from === '' || (isRange && to === '') || (hasTime && (times.from === '' || (isRange && times.to === '')))
  const isBackwards = isRange && !isEmpty && moment(to, times.to) < moment(from, times.from)

  const onDay = (day: string) => {
    if (!isRange) return setFrom(day)
    if (!isSecond) {
      setFrom(day)
      setTo(day)
    } else if (day < from) {
      setTo(from)
      setFrom(day)
    } else setTo(day)
    setSecond(!isSecond)
  }
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault()
        event.stopPropagation()
        if (isEmpty || isBackwards) return
        onPick({ date_from: moment(from, times.from), date_to: isRange ? moment(to, times.to) : null, explicitDate: hasTime })
      }}
    >
      <div className="flex items-center justify-between border-b border-line py-1.5 pr-1.5 pl-3">
        <h3 className="font-semibold">{isRange ? 'Select a date range' : 'Select a date'}</h3>
        <IconButton label="Back to the list" icon={<X size={16} aria-hidden />} onClick={onBack} />
      </div>
      <div className="flex justify-center p-2">
        <Calendar from={from || null} to={isRange ? to || null : from || null} onPick={onDay} months={isRange && !isPhone ? 2 : 1} />
      </div>
      <div className="flex flex-wrap items-end gap-2 px-3 pb-3">
        <Field label="From">
          <Input type="date" value={from} onValueChange={setFrom} />
        </Field>
        {hasTime && (
          <Field label="Start time">
            <Input type="time" value={times.from} onValueChange={(time) => setTimes({ ...times, from: time })} />
          </Field>
        )}
        {isRange && (
          <Field label="To" error={isBackwards ? 'This is before the start.' : undefined}>
            <Input type="date" value={to} onValueChange={setTo} />
          </Field>
        )}
        {isRange && hasTime && (
          <Field label="End time">
            <Input type="time" value={times.to} onValueChange={(time) => setTimes({ ...times, to: time })} />
          </Field>
        )}
      </div>
      <div className="flex flex-wrap items-center justify-end gap-2 border-t border-line p-2">
        {withTime && (
          <span className="mr-auto pl-1">
            <Switch label="Include time?" checked={hasTime} onChange={setHasTime} />
          </span>
        )}
        <Button onClick={onBack}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={isEmpty || isBackwards}>
          Apply
        </Button>
      </div>
    </form>
  )
}
