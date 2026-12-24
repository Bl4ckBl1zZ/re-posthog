import { Calendar } from 'lucide-react'
import { useState } from 'react'

import { Button } from '@/components/button'
import { Field, Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { POPUP_ITEM } from '@/components/popup'
import { Select } from '@/components/select'
import { Checkbox, Switch } from '@/components/switch'
import { cx } from '@/lib/cx'
import { DATE_PRESETS, DATE_UNITS, type DateRange, type DateUnit, describeDateRange, isAbsoluteDate, parseRolling } from '@/lib/date-range'

import type { DashboardFilters } from './api'

type Dates = Pick<DashboardFilters, 'date_from' | 'date_to' | 'explicitDate'>

const UNITS = (Object.keys(DATE_UNITS) as DateUnit[]).map((value) => ({ value, label: `${DATE_UNITS[value]}s` }))
const hasTime = (date: string | null) => isAbsoluteDate(date) && date.length > 10
const timeOf = (date: string) => date.slice(11, 16)

/** `18 Dec 2026 09:00 – 20 Dec 2026`: the time of the day too, if it is there. */
export function describeDates({ date_from = null, date_to = null }: Dates): string {
  if (!hasTime(date_from) && !hasTime(date_to)) return describeDateRange({ date_from, date_to })
  const part = (date: string) => describeDateRange({ date_from: date.slice(0, 10), date_to: date.slice(0, 10) }) + (hasTime(date) ? ` ${timeOf(date)}` : '')
  const from = date_from === null ? 'the start' : isAbsoluteDate(date_from) ? part(date_from) : describeDateRange({ date_from, date_to: null })
  if (date_to === null) return `Since ${from}`
  const to = isAbsoluteDate(date_to) ? part(date_to) : date_to
  // On one day, the day is said once.
  if (isAbsoluteDate(date_from) && isAbsoluteDate(date_to) && hasTime(date_from) && hasTime(date_to) && date_from.slice(0, 10) === date_to.slice(0, 10)) return `${from}–${timeOf(date_to)}`
  return `${from} – ${to}`
}

interface DatesPickerProps {
  value: Dates
  onChange: (dates: { date_from: string | null; date_to: string | null; explicitDate: boolean | null }) => void
  /** What counts while there are no dates. */
  placeholder: string
  label?: string
  /** For the shortcut that opens it. */
  open?: boolean | undefined
  onOpenChange?: ((open: boolean) => void) | undefined
}

/** Dates for many insights at once: ready ranges, the last so many, or dates of one's own, also with a time. */
export function DatesPicker({ value, onChange, placeholder, label = 'Date range', open: isOpen, onOpenChange }: DatesPickerProps) {
  const [own, setOwn] = useState(false)
  const open = isOpen ?? own
  const setOpen = (next: boolean) => {
    setOwn(next)
    onOpenChange?.(next)
  }
  const { date_from = null, date_to = null } = value
  const isUnset = date_from === null && date_to === null
  const text = isUnset ? placeholder : describeDates(value)
  const pick = (range: DateRange, isExact = false) => {
    onChange({ ...range, explicitDate: isExact ? true : null })
    setOpen(false)
  }
  const entry = (isActive: boolean) => cx(POPUP_ITEM, 'hover:bg-sunken', isActive && 'bg-accent-soft font-medium text-accent')
  return (
    <Popover
      label={label}
      open={open}
      onOpenChange={setOpen}
      trigger={
        <Button icon={<Calendar size={14} className="text-muted" aria-hidden />} aria-label={`${label}: ${text}`}>
          {text}
        </Button>
      }
    >
      <div className="flex flex-col sm:flex-row">
        <div className="flex flex-col content-start p-1 sm:w-72">
          <button type="button" aria-pressed={isUnset} onClick={() => pick({ date_from: null, date_to: null })} className={entry(isUnset)}>
            {placeholder}
          </button>
          <div className="grid grid-cols-2">
            {DATE_PRESETS.map((preset) => {
              const isActive = preset.date_from === date_from && preset.date_to === date_to
              return (
                <button key={preset.label} type="button" aria-pressed={isActive} onClick={() => pick({ date_from: preset.date_from, date_to: preset.date_to })} className={entry(isActive)}>
                  {preset.label}
                </button>
              )
            })}
          </div>
        </div>
        <div className="flex flex-col gap-4 border-t border-line p-3 sm:w-72 sm:border-t-0 sm:border-l">
          <Rolling value={value} onPick={pick} />
          <Fixed value={value} onPick={pick} />
        </div>
      </div>
    </Popover>
  )
}

interface PartProps {
  value: Dates
  onPick: (range: DateRange, isExact?: boolean) => void
}

function Rolling({ value, onPick }: PartProps) {
  const current = value.date_to ? null : parseRolling(value.date_from ?? null)
  const [count, setCount] = useState(String(current?.count ?? 7))
  const [unit, setUnit] = useState<DateUnit>(current?.unit ?? 'd')
  const isValid = /^[1-9]\d{0,3}$/.test(count)
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(event) => {
        event.preventDefault()
        event.stopPropagation()
        if (isValid) onPick({ date_from: `-${count}${unit}`, date_to: null })
      }}
    >
      <p className="text-xs font-medium text-muted">In the last</p>
      <div className="flex items-center gap-2">
        <Input inputMode="numeric" aria-label="Amount" aria-invalid={!isValid || undefined} value={count} onValueChange={setCount} />
        <Select aria-label="Unit" inline options={UNITS} value={unit} onChange={setUnit} />
        <Button type="submit" size="sm" disabled={!isValid}>
          Apply
        </Button>
      </div>
    </form>
  )
}

/** As the browser writes a day, or a day with a time. */
const toBox = (date: string | null | undefined, withTime: boolean, usual: string) =>
  !isAbsoluteDate(date ?? null) ? '' : withTime ? `${date!.slice(0, 10)}T${hasTime(date!) ? timeOf(date!) : usual}` : date!.slice(0, 10)

function Fixed({ value, onPick }: PartProps) {
  const [withTime, setWithTime] = useState(hasTime(value.date_from ?? null) || hasTime(value.date_to ?? null))
  const [from, setFrom] = useState(toBox(value.date_from, withTime, '00:00'))
  const [to, setTo] = useState(toBox(value.date_to, withTime, '23:59'))
  const [isExact, setExact] = useState(value.explicitDate === true)
  const isBackwards = from !== '' && to !== '' && to < from
  const type = withTime ? 'datetime-local' : 'date'
  // The last minute belongs to the range as a whole.
  const written = (box: string, seconds: string) => (withTime ? `${box.slice(0, 16).replace('T', ' ')}:${seconds}` : box)
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(event) => {
        event.preventDefault()
        event.stopPropagation()
        if (from !== '' && !isBackwards) onPick({ date_from: written(from, '00'), date_to: to === '' ? null : written(to, '59') }, withTime && isExact)
      }}
    >
      <p className="text-xs font-medium text-muted">Fixed dates</p>
      <Field label="From">
        <Input type={type} value={from} onValueChange={setFrom} />
      </Field>
      <Field label="To" hint="Leave empty for until now" error={isBackwards ? 'This is before the start.' : undefined}>
        <Input type={type} value={to} onValueChange={setTo} />
      </Field>
      <Checkbox
        label="Include time"
        checked={withTime}
        onChange={(on) => {
          setWithTime(on)
          setFrom(from === '' ? '' : on ? `${from.slice(0, 10)}T00:00` : from.slice(0, 10))
          setTo(to === '' ? '' : on ? `${to.slice(0, 10)}T23:59` : to.slice(0, 10))
          // Who asks for a time means that time.
          setExact(on)
        }}
      />
      {withTime && <Switch label="Exact time range" hint="Without it, the range is rounded to whole days." checked={isExact} onChange={setExact} />}
      <Button type="submit" size="sm" disabled={from === '' || isBackwards}>
        Use fixed dates
      </Button>
    </form>
  )
}
