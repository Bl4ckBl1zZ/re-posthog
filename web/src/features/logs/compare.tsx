import { GitCompareArrows, X } from 'lucide-react'

import { Button, IconButton } from '@/components/button'
import { Menu, MenuChoice, MenuItem, MenuSeparator } from '@/components/menu'
import type { DateRange } from '@/lib/date-range'

import type { Comparison } from './search'
import { describeRange, toWindow } from './time-range'

const DAY = 86_400_000
const PRESETS: { value: Comparison; label: string; back: number }[] = [
  { value: 'previous', label: 'Preceding period', back: Infinity },
  { value: 'day', label: 'Same time yesterday', back: DAY },
  { value: 'week', label: 'Same time last week', back: 7 * DAY },
]

/** The two times would overlap, so that the same spans were on both sides. */
export const isTooWide = (range: DateRange, back: number) => {
  const { from, to } = toWindow(range)
  return to - from > back
}

export function CompareMenu({
  dateRange,
  value,
  onChange,
}: {
  dateRange: DateRange
  value: Comparison | undefined
  onChange: (value: Comparison | undefined) => void
}) {
  return (
    <Menu
      align="end"
      trigger={
        <Button size="sm" aria-pressed={value !== undefined} icon={<GitCompareArrows size={14} aria-hidden />}>
          Compare
        </Button>
      }
    >
      <MenuChoice
        label="Compare this time range"
        value={value ?? ''}
        options={PRESETS.map((preset) => ({
          value: preset.value,
          label: isTooWide(dateRange, preset.back) ? <span className="text-muted">{preset.label} (range too wide)</span> : preset.label,
        }))}
        onChange={(picked) => {
          const preset = PRESETS.find((one) => one.value === picked)
          if (preset && !isTooWide(dateRange, preset.back)) onChange(preset.value)
        }}
      />
      {value !== undefined && (
        <>
          <MenuSeparator />
          <MenuItem icon={<X size={14} aria-hidden />} onSelect={() => onChange(undefined)}>
            Exit comparison
          </MenuItem>
        </>
      )}
    </Menu>
  )
}

export function CompareBar({
  current,
  baseline,
  comparison,
  timeZone,
  onExit,
}: {
  current: DateRange
  baseline: DateRange
  comparison: Comparison
  timeZone: string
  onExit: () => void
}) {
  return (
    <div className="flex items-center gap-2 border-b border-line bg-accent-soft px-3 py-1 text-xs">
      <span className="min-w-0 flex-1">
        <span className="font-semibold">Current</span> {describeRange(current, timeZone)} <span className="text-muted">vs</span>{' '}
        <span className="font-semibold">Baseline</span> {describeRange(baseline, timeZone)}{' '}
        <span className="text-muted">({PRESETS.find(({ value }) => value === comparison)?.label.toLowerCase()})</span>
      </span>
      <IconButton size="sm" label="Exit comparison" icon={<X size={14} aria-hidden />} onClick={onExit} />
    </div>
  )
}
