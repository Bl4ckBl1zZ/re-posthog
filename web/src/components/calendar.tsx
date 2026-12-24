import { ChevronLeft, ChevronRight } from 'lucide-react'
import { type KeyboardEvent, useRef, useState } from 'react'

import { cx } from '@/lib/cx'
import { addDays, addMonths, dayOfWeek, showDay, startOfMonth, todayOfProject, weekStartOfProject } from '@/lib/date-range'

import { IconButton } from './button'

interface CalendarProps {
  /** Days such as `2026-12-22`. */
  from: string | null
  /** The end of a range. The same as `from` for one day. */
  to: string | null
  onPick: (day: string) => void
  months?: 1 | 2
}

const DAYS = ['Su', 'Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa']
const monthName = new Intl.DateTimeFormat('en-GB', { month: 'long', year: 'numeric', timeZone: 'UTC' })

/** One or two months to pick days from. The arrow keys go from day to day. */
export function Calendar({ from, to, onPick, months = 1 }: CalendarProps) {
  const today = todayOfProject()
  const weekStart = weekStartOfProject()
  const box = useRef<HTMLDivElement>(null)
  const [first, setFirst] = useState(() => {
    const start = startOfMonth(from ?? today)
    // The end stays in sight, and what is still to come is not the half of it.
    return months === 2 && startOfMonth(to ?? today) === start ? addMonths(start, -1) : start
  })
  /** The only day that Tab stops at. */
  const [focused, setFocused] = useState(from ?? today)

  const go = (day: string) => {
    setFocused(day)
    if (day < first) setFirst(startOfMonth(day))
    else if (day >= addMonths(first, months)) setFirst(addMonths(startOfMonth(day), 1 - months))
    requestAnimationFrame(() => box.current?.querySelector<HTMLElement>(`[data-day="${day}"][data-own]`)?.focus())
  }
  const onKeyDown = (event: KeyboardEvent) => {
    const steps: Record<string, string | undefined> = {
      ArrowLeft: addDays(focused, -1),
      ArrowRight: addDays(focused, 1),
      ArrowUp: addDays(focused, -7),
      ArrowDown: addDays(focused, 7),
      PageUp: addMonths(focused, -1),
      PageDown: addMonths(focused, 1),
    }
    const next = steps[event.key]
    if (next === undefined) return
    event.preventDefault()
    go(next)
  }
  const isInSight = focused >= first && focused < addMonths(first, months)

  return (
    <div ref={box} className="flex items-start gap-4 tabular-nums">
      {Array.from({ length: months }, (_, index) => {
        const month = addMonths(first, index)
        const start = addDays(month, -dayOfWeek(month, weekStart))
        const end = addMonths(month, 1)
        const weeks = Math.ceil((dayOfWeek(month, weekStart) + Number(addDays(end, -1).slice(8))) / 7)
        const title = monthName.format(new Date(`${month}T00:00:00Z`))
        return (
          <div key={index} className="w-63">
            <div className="flex h-8 items-center">
              <span className="w-8">
                {index === 0 && <IconButton label="Previous month" icon={<ChevronLeft size={16} aria-hidden />} onClick={() => setFirst(addMonths(first, -1))} />}
              </span>
              <span aria-live="polite" className="flex-1 text-center text-xs font-semibold text-muted uppercase">
                {title}
              </span>
              <span className="w-8">
                {index === months - 1 && <IconButton label="Next month" icon={<ChevronRight size={16} aria-hidden />} onClick={() => setFirst(addMonths(first, 1))} />}
              </span>
            </div>
            <table aria-label={title} onKeyDown={onKeyDown} className="w-full table-fixed border-separate border-spacing-x-0 border-spacing-y-0.5">
              <thead>
                <tr>
                  {DAYS.map((_, day) => (
                    <th key={day} scope="col" className="h-7 text-xs font-bold text-muted uppercase">
                      {DAYS[(day + weekStart) % 7]}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {Array.from({ length: weeks }, (_row, week) => (
                  <tr key={week}>
                    {DAYS.map((_name, weekday) => {
                      const day = addDays(start, week * 7 + weekday)
                      const isOwn = day >= month && day < end
                      const isEdge = day === from || day === to
                      const isBetween = from !== null && to !== null && day > from && day < to
                      const isStop = isInSight ? day === focused && isOwn : index === 0 && day === month
                      return (
                        <td key={weekday} className="p-0">
                          <button
                            type="button"
                            data-day={day}
                            data-own={isOwn || undefined}
                            tabIndex={isStop ? 0 : -1}
                            aria-pressed={isEdge || isBetween}
                            aria-current={day === today ? 'date' : undefined}
                            onClick={() => {
                              setFocused(day)
                              onPick(day)
                            }}
                            className={cx(
                              'relative h-8 w-full rounded-md text-center',
                              (isOwn || isEdge) && 'font-medium',
                              isEdge ? 'bg-solid text-on-solid' : isBetween ? 'bg-accent-soft' : 'hover:bg-sunken',
                              isBetween && weekday > 0 && 'rounded-l-none',
                              isBetween && weekday < 6 && 'rounded-r-none',
                              isEdge && from !== to && day === from && weekday < 6 && 'rounded-r-none',
                              isEdge && from !== to && day === to && weekday > 0 && 'rounded-l-none',
                              !isOwn && !isEdge && 'text-muted',
                              day === today && 'after:absolute after:bottom-1 after:left-1/2 after:size-1 after:-translate-x-1/2 after:rounded-full after:bg-current',
                            )}
                          >
                            <span aria-hidden>{Number(day.slice(8))}</span>
                            <span className="sr-only">{showDay(day)}</span>
                          </button>
                        </td>
                      )
                    })}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )
      })}
    </div>
  )
}
