import { Calendar } from 'lucide-react'
import { useState } from 'react'

import { cx } from '@/lib/cx'
import {
  DATE_PRESETS,
  DATE_UNITS,
  type DateRange,
  type DateUnit,
  describeDateRange,
  isAbsoluteDate,
  parseRolling,
} from '@/lib/date-range'

import { Button } from './button'
import { Field, Input } from './field'
import { Popover } from './popover'
import { POPUP_ITEM } from './popup'
import { Select } from './select'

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
}

/** Picks a range in PostHog's format. Dates are in the time zone of the project. */
export function DateRangePicker({ value, onChange, label = 'Date range', placeholder }: DateRangePickerProps) {
  const [open, setOpen] = useState(false)
  const pick = (range: DateRange) => {
    onChange(range)
    setOpen(false)
  }
  const isUnset = value.date_from === null && value.date_to === null
  const text = isUnset && placeholder !== undefined ? placeholder : describeDateRange(value)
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
        <div className="grid grid-cols-2 content-start p-1 sm:w-72">
          {DATE_PRESETS.map((preset) => {
            const active = preset.date_from === value.date_from && preset.date_to === value.date_to
            return (
              <button
                key={preset.label}
                type="button"
                aria-pressed={active}
                onClick={() => pick({ date_from: preset.date_from, date_to: preset.date_to })}
                className={cx(POPUP_ITEM, 'hover:bg-sunken', active && 'bg-accent-soft font-medium text-accent')}
              >
                {preset.label}
              </button>
            )
          })}
        </div>
        <div className="flex flex-col gap-4 border-t border-line p-3 sm:w-64 sm:border-t-0 sm:border-l">
          <Rolling value={value} onPick={pick} />
          <Fixed value={value} onPick={pick} />
        </div>
      </div>
    </Popover>
  )
}

interface PartProps {
  value: DateRange
  onPick: (range: DateRange) => void
}

function Rolling({ value, onPick }: PartProps) {
  const current = value.date_to === null ? parseRolling(value.date_from) : null
  const [count, setCount] = useState(String(current?.count ?? 7))
  const [unit, setUnit] = useState<DateUnit>(current?.unit ?? 'd')
  const valid = /^[1-9]\d{0,3}$/.test(count)
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(event) => {
        event.preventDefault()
        if (valid) onPick({ date_from: `-${count}${unit}`, date_to: null })
      }}
    >
      <p className="text-xs font-medium text-muted">Rolling</p>
      <div className="flex items-center gap-2">
        <span>Last</span>
        <Field label="Amount" hideLabel>
          <Input inputMode="numeric" value={count} onValueChange={setCount} />
        </Field>
        <Select aria-label="Unit" inline options={UNIT_OPTIONS} value={unit} onChange={setUnit} />
      </div>
      <Button type="submit" size="sm" disabled={!valid}>
        Use rolling range
      </Button>
    </form>
  )
}

function Fixed({ value, onPick }: PartProps) {
  const [from, setFrom] = useState(isAbsoluteDate(value.date_from) ? value.date_from.slice(0, 10) : '')
  const [to, setTo] = useState(isAbsoluteDate(value.date_to) ? value.date_to.slice(0, 10) : '')
  const backwards = from !== '' && to !== '' && to < from
  return (
    <form
      className="flex flex-col gap-2"
      onSubmit={(event) => {
        event.preventDefault()
        onPick({ date_from: from, date_to: to === '' ? null : to })
      }}
    >
      <p className="text-xs font-medium text-muted">Fixed dates</p>
      <Field label="From">
        <Input type="date" value={from} onValueChange={setFrom} />
      </Field>
      <Field
        label="To"
        hint="Leave empty for until now"
        error={backwards ? 'This is before the start.' : undefined}
      >
        <Input type="date" value={to} onValueChange={setTo} />
      </Field>
      <Button type="submit" size="sm" disabled={from === '' || backwards}>
        Use fixed dates
      </Button>
    </form>
  )
}
