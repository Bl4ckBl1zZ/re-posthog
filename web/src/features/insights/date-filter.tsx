import { Calendar, ChevronLeft, ChevronRight } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Popover } from '@/components/popover'
import { POPUP_ITEM } from '@/components/popup'
import { Select } from '@/components/select'
import { Checkbox, Switch } from '@/components/switch'
import { Tooltip } from '@/components/tooltip'
import { cx } from '@/lib/cx'
import { DATE_PRESETS, DATE_UNITS, type DateRange, type DateUnit, describeDateRange, isAbsoluteDate, parseRolling } from '@/lib/date-range'

import { clockOf, describeEarlier, describeResolved, resolveCompared, resolveRange, toDay, WEEK, weeksOf } from './dates'
import type { InsightDates } from './query'

const UNITS = (Object.keys(DATE_UNITS) as DateUnit[]).map((value) => ({ value, label: `${DATE_UNITS[value]}s` }))
/** What an insight without dates shows. */
export const USUAL_RANGE: DateRange = { date_from: '-7d', date_to: null }

export const rangeOf = (dates: InsightDates | null | undefined): DateRange => ({ date_from: dates?.date_from ?? USUAL_RANGE.date_from, date_to: dates?.date_to ?? null })

type View = 'presets' | 'since' | 'fixed'

interface DateFilterProps {
  value: InsightDates | null | undefined
  /** Only what has changed. */
  onChange: (dates: InsightDates) => void
  /** Retention looks at periods, so it has no running one to leave out. */
  canExclude?: boolean
  disabled?: boolean
}

/** The dates of an insight: ready ranges, the last so many, dates of one's own, also with a time. */
export function DateFilter({ value, onChange, canExclude = true, disabled = false }: DateFilterProps) {
  const { team } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const [view, setView] = useState<View>('presets')
  const range = rangeOf(value)
  const isExact = value?.explicitDate === true
  const now = clockOf(team.timezone)
  const datesOf = (one: DateRange) => {
    const resolved = resolveRange(one, now, { isExact })
    return resolved ? describeResolved(resolved) : 'From the first event'
  }
  const pick = (next: DateRange, exact = false) => {
    onChange({ ...next, explicitDate: exact || undefined })
    setOpen(false)
  }
  const text = describeDateRange(range)
  const left = value?.daysOfWeek
  return (
    <Popover
      label="Date range"
      open={open}
      onOpenChange={(next) => {
        setOpen(next)
        if (next) setView('presets')
      }}
      trigger={
        <Button size="sm" disabled={disabled} icon={<Calendar size={14} className="text-muted" aria-hidden />} aria-label={`Date range: ${text}`} title={datesOf(range)}>
          {text}
          {(value?.excludeIncompletePeriods || left) && <span className="text-muted">*</span>}
        </Button>
      }
    >
      {view === 'presets' ? (
        // As wide as the calendar on phones. If the popup grew there, the browser would let the page scroll sideways.
        <div className="flex w-72 flex-col p-1 max-sm:w-[calc(100vw-18px)]">
          {DATE_PRESETS.map((preset) => {
            const isActive = preset.date_from === range.date_from && preset.date_to === range.date_to
            return (
              <Tooltip key={preset.label} side="right" content={datesOf(preset)}>
                <button type="button" aria-pressed={isActive} onClick={() => pick({ date_from: preset.date_from, date_to: preset.date_to })} className={cx(POPUP_ITEM, 'hover:bg-sunken', isActive && 'bg-accent-soft font-medium text-accent')}>
                  {preset.label}
                </button>
              </Tooltip>
            )
          })}
          <Rolling range={range} onPick={pick} datesOf={datesOf} />
          <button type="button" onClick={() => setView('since')} className={cx(POPUP_ITEM, 'hover:bg-sunken')}>
            From custom date until now…
          </button>
          <button type="button" onClick={() => setView('fixed')} className={cx(POPUP_ITEM, 'hover:bg-sunken')}>
            Custom fixed date range…
          </button>
          {canExclude && (
            <div className="mt-1 flex flex-col gap-2 border-t border-line p-2">
              <Switch label="Exclude incomplete periods" hint="Leaves out the day, week or month that still runs." checked={value?.excludeIncompletePeriods === true} onChange={(on) => onChange({ excludeIncompletePeriods: on || undefined })} />
              <div role="group" aria-label="Days of the week" className="flex flex-wrap gap-1">
                {WEEK.map((name, index) => {
                  const day = index + 1
                  const isOn = !left?.length || left.includes(day)
                  return (
                    <button
                      key={name}
                      type="button"
                      aria-pressed={isOn}
                      onClick={() => {
                        const all = left?.length ? left : [1, 2, 3, 4, 5, 6, 7]
                        const next = isOn ? all.filter((one) => one !== day) : [...all, day].sort((a, b) => a - b)
                        // No day at all would show nothing.
                        if (next.length > 0) onChange({ daysOfWeek: next.length === 7 ? undefined : next })
                      }}
                      className={cx('h-7 rounded-md border px-1.5 text-xs', isOn ? 'border-accent bg-accent-soft text-accent' : 'border-line text-muted')}
                    >
                      {name}
                    </button>
                  )
                })}
              </div>
            </div>
          )}
        </div>
      ) : (
        <Custom key={view} isOpenEnd={view === 'since'} range={range} isExact={isExact} today={now} onBack={() => setView('presets')} onPick={pick} />
      )}
    </Popover>
  )
}

interface RollingProps {
  range: DateRange
  onPick: (range: DateRange) => void
  datesOf: (range: DateRange) => string
}

function Rolling({ range, onPick, datesOf }: RollingProps) {
  const current = range.date_to === null ? parseRolling(range.date_from) : null
  const [count, setCount] = useState(String(current?.count ?? 7))
  const [unit, setUnit] = useState<DateUnit>(current?.unit ?? 'd')
  const isValid = /^[1-9]\d{0,3}$/.test(count)
  const next: DateRange = { date_from: `-${count}${unit}`, date_to: null }
  return (
    <form
      className="flex items-center gap-1.5 px-2 py-1"
      title={isValid ? datesOf(next) : undefined}
      onSubmit={(event) => {
        event.preventDefault()
        event.stopPropagation()
        if (isValid) onPick(next)
      }}
    >
      In the last
      <span className="w-14">
        <Input inputMode="numeric" aria-label="Amount" aria-invalid={!isValid || undefined} value={count} onValueChange={setCount} />
      </span>
      <Select aria-label="Unit" inline options={UNITS} value={unit} onChange={setUnit} />
      <Button type="submit" size="sm" disabled={!isValid}>
        Apply
      </Button>
    </form>
  )
}

const MONTH = new Intl.DateTimeFormat('en-GB', { month: 'long', year: 'numeric', timeZone: 'UTC' })
const timeOf = (date: string | null, usual: string) => (date !== null && date.length > 10 ? date.slice(11, 16) : usual)

interface CustomProps {
  /** Until now, so only the first day is picked. */
  isOpenEnd: boolean
  range: DateRange
  isExact: boolean
  today: Date
  onBack: () => void
  onPick: (range: DateRange, isExact: boolean) => void
}

/** Two months side by side. The first click is the start, the second one the end. */
function Custom({ isOpenEnd, range, isExact, today, onBack, onPick }: CustomProps) {
  const [from, setFrom] = useState(isAbsoluteDate(range.date_from) ? range.date_from.slice(0, 10) : '')
  const [to, setTo] = useState(!isOpenEnd && isAbsoluteDate(range.date_to) ? range.date_to.slice(0, 10) : '')
  const [hasTime, setHasTime] = useState((range.date_from?.length ?? 0) > 10 && isAbsoluteDate(range.date_from))
  const [fromTime, setFromTime] = useState(timeOf(range.date_from, '00:00'))
  const [toTime, setToTime] = useState(timeOf(range.date_to, '23:59'))
  const [exact, setExact] = useState(isExact)
  const months = isOpenEnd ? 1 : 2
  const [first, setFirst] = useState(() => {
    const shown = from === '' ? today : new Date(`${from}T00:00:00Z`)
    const back = from === '' ? months - 1 : 0
    return { year: shown.getUTCFullYear(), month: shown.getUTCMonth() - back }
  })
  const choose = (day: string) => {
    if (isOpenEnd || from === '' || to !== '' || day < from) {
      setFrom(day)
      setTo('')
    } else setTo(day)
  }
  const last = isOpenEnd ? '' : to || from
  const isBackwards = !isOpenEnd && from !== '' && hasTime && `${last}T${toTime}` <= `${from}T${fromTime}`
  const apply = () =>
    onPick(
      {
        date_from: hasTime ? `${from}T${fromTime}:00` : from,
        date_to: isOpenEnd ? null : hasTime ? `${last}T${toTime}:00` : last,
      },
      hasTime && exact,
    )
  return (
    <div className="flex flex-col gap-3 p-3">
      <div className="flex items-center gap-2">
        <Button size="sm" variant="ghost" icon={<ChevronLeft size={14} aria-hidden />} onClick={onBack}>
          Back
        </Button>
        <span className="flex-1 text-center font-medium">{isOpenEnd ? 'From custom date until now' : 'Custom fixed date range'}</span>
        <IconButton size="sm" label="Earlier months" icon={<ChevronLeft size={14} aria-hidden />} onClick={() => setFirst({ ...first, month: first.month - 1 })} />
        <IconButton size="sm" label="Later months" icon={<ChevronRight size={14} aria-hidden />} onClick={() => setFirst({ ...first, month: first.month + 1 })} />
      </div>
      <div className="flex flex-wrap gap-4">
        {Array.from({ length: months }, (_, index) => {
          const start = new Date(Date.UTC(first.year, first.month + index, 1))
          return <Month key={index} start={start} from={from} to={isOpenEnd && from !== '' ? toDay(today) : last} today={toDay(today)} onPick={choose} />
        })}
      </div>
      <Checkbox label="Include time" checked={hasTime} onChange={setHasTime} />
      {hasTime && (
        <div className="flex flex-wrap items-center gap-2">
          <TimeField label="Start time" value={fromTime} onChange={setFromTime} />
          {!isOpenEnd && (
            <>
              –<TimeField label="End time" value={toTime} onChange={setToTime} />
            </>
          )}
          <Switch label="Exact time range" hint="Does not round to whole days." checked={exact} onChange={setExact} />
        </div>
      )}
      {isBackwards && <p className="text-xs text-danger">This ends before it starts.</p>}
      <div className="flex items-center gap-2">
        <span className="min-w-0 flex-1 text-muted">{from === '' ? 'Choose the first day.' : isOpenEnd ? `Since ${from}` : to === '' ? `${from}, choose the last day.` : `${from} – ${to}`}</span>
        <Button size="sm" onClick={onBack}>
          Cancel
        </Button>
        <Button size="sm" variant="primary" disabled={from === '' || isBackwards} onClick={apply}>
          Apply
        </Button>
      </div>
    </div>
  )
}

function TimeField({ label, value, onChange }: { label: string; value: string; onChange: (value: string) => void }) {
  return (
    <span className="w-28">
      <Input type="time" aria-label={label} value={value} onValueChange={(next) => next !== '' && onChange(next.slice(0, 5))} />
    </span>
  )
}

interface MonthProps {
  start: Date
  from: string
  to: string
  today: string
  onPick: (day: string) => void
}

function Month({ start, from, to, today, onPick }: MonthProps): ReactNode {
  const month = start.getUTCMonth()
  return (
    <table aria-label={MONTH.format(start)} className="text-center text-xs">
      <caption className="pb-1 font-medium">{MONTH.format(start)}</caption>
      <thead>
        <tr>
          {WEEK.map((day) => (
            <th key={day} scope="col" className="size-8 font-normal text-muted">
              {day.slice(0, 2)}
            </th>
          ))}
        </tr>
      </thead>
      <tbody>
        {weeksOf(start.getUTCFullYear(), month).map((week) => (
          <tr key={toDay(week[0]!)}>
            {week.map((date) => {
              const day = toDay(date)
              // Those of the month beside it are in its own table.
              if (date.getUTCMonth() !== month) return <td key={day} />
              const isEdge = day === from || day === to
              const isInside = from !== '' && day > from && day < to
              return (
                <td key={day} className={cx('p-0', isInside && 'bg-accent-soft')}>
                  <button
                    type="button"
                    aria-pressed={isEdge || isInside}
                    disabled={day > today}
                    onClick={() => onPick(day)}
                    className={cx('relative size-8 rounded-md disabled:opacity-40', isEdge ? 'bg-solid text-on-solid' : 'not-disabled:hover:bg-sunken', day === today && !isEdge && 'font-semibold text-accent')}
                  >
                    <span aria-hidden>{date.getUTCDate()}</span>
                    <span className="sr-only">{day}</span>
                  </button>
                </td>
              )
            })}
          </tr>
        ))}
      </tbody>
    </table>
  )
}

interface CompareFilterProps {
  value: { compare?: boolean | undefined; compare_to?: string | undefined } | null | undefined
  dates: InsightDates | null | undefined
  onChange: (value: { compare: true; compare_to?: string } | undefined) => void
  disabled?: boolean
}

/** Against which time the numbers are held: the one before, or any that is so much earlier. */
export function CompareFilter({ value, dates, onChange, disabled = false }: CompareFilterProps) {
  const { team } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const isOn = value?.compare === true
  const to = isOn ? value.compare_to || undefined : undefined
  const [, storedCount = '1', storedUnit = 'm'] = /^-(\d+)([hdwmy])$/.exec(to ?? '') ?? []
  const [count, setCount] = useState(storedCount)
  const [unit, setUnit] = useState<DateUnit>(storedUnit as DateUnit)
  const range = resolveRange(rangeOf(dates), clockOf(team.timezone))
  const datesOf = (earlier: string | undefined) => {
    const compared = range && resolveCompared(range, earlier)
    return compared ? describeResolved(compared) : 'The time right before'
  }
  const pick = (next: { compare: true; compare_to?: string } | undefined) => {
    onChange(next)
    setOpen(false)
  }
  const isValid = /^[1-9]\d{0,3}$/.test(count)
  const text = !isOn ? 'No comparison' : to === undefined ? 'Compare to previous period' : `Compare to ${describeEarlier(to)}`
  const entry = (isActive: boolean) => cx(POPUP_ITEM, 'hover:bg-sunken', isActive && 'bg-accent-soft font-medium text-accent')
  return (
    <Popover
      label="Comparison"
      open={open}
      onOpenChange={setOpen}
      trigger={
        <Button size="sm" disabled={disabled} aria-label={`Comparison: ${text}`} title={isOn ? datesOf(to) : undefined}>
          {text}
        </Button>
      }
    >
      <div className="flex w-80 flex-col p-1">
        <button type="button" aria-pressed={!isOn} className={entry(!isOn)} onClick={() => pick(undefined)}>
          No comparison between periods
        </button>
        <Tooltip side="right" content={datesOf(undefined)}>
          <button type="button" aria-pressed={isOn && to === undefined} className={entry(isOn && to === undefined)} onClick={() => pick({ compare: true })}>
            Compare to previous period
          </button>
        </Tooltip>
        <form
          className={cx('flex items-center gap-1.5 rounded-sm px-2 py-1', to !== undefined && 'bg-accent-soft')}
          title={isValid ? datesOf(`-${count}${unit}`) : undefined}
          onSubmit={(event) => {
            event.preventDefault()
            event.stopPropagation()
            if (isValid) pick({ compare: true, compare_to: `-${count}${unit}` })
          }}
        >
          Compare to
          <span className="w-14">
            <Input inputMode="numeric" aria-label="How much earlier" aria-invalid={!isValid || undefined} value={count} onValueChange={setCount} />
          </span>
          <Select inline aria-label="Unit of the comparison" options={UNITS.filter(({ value: one }) => one !== 'M' && one !== 'q')} value={unit} onChange={setUnit} />
          earlier
          <Button type="submit" size="sm" disabled={!isValid}>
            Apply
          </Button>
        </form>
      </div>
    </Popover>
  )
}
