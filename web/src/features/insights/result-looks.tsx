import { Eye, EyeOff } from 'lucide-react'

import { seriesKey, seriesLabels, type TrendResult } from '@/charts'
import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { Select, type SelectOption } from '@/components/select'
import { colorLook } from '@/features/sql/looks'

import { customizationsOf, customize, customizeBy, isByPosition, isStacked, slotOf } from './looks'
import { Setting } from './parts'
import { displayOf, type InsightQuery, isTotal } from './query'

const COLOURS = ['Blue', 'Orange', 'Teal', 'Yellow', 'Pink', 'Green', 'Purple', 'Red']

const AXES = [
  { value: 'auto', label: 'Auto' },
  { value: 'left', label: 'Left' },
  { value: 'right', label: 'Right' },
]

const WAYS: SelectOption<'value' | 'position'>[] = [
  { value: 'value', label: 'What it is', description: 'The look stays with the series and value.' },
  { value: 'position', label: 'Its place', description: 'The first result always has the first look.' },
]

/** So many are enough to find what matters, and a breakdown can have hundreds. */
const MOST = 25

function Swatch({ slot, color }: { slot: number; color?: string | undefined }) {
  return <span aria-hidden className="size-3.5 shrink-0 rounded-full" style={{ background: color ?? `var(--chart-${(slot % COLOURS.length) + 1})` }} />
}

interface ResultLooksProps {
  query: InsightQuery
  onChange: (query: InsightQuery) => void
  /** Of this query, since names and values are only known from them. */
  results: readonly TrendResult[]
}

/** Colour, name and axis of each result, and which ones are hidden at first. */
export function ResultLooks({ query, onChange, results }: ResultLooksProps) {
  const chosen = customizationsOf(query, results)
  const labels = seriesLabels(results)
  const keys = results.map(seriesKey)
  // Two periods of a series look the same.
  const rows = [...new Set(keys)].map((key) => keys.indexOf(key))
  const display = displayOf(query)
  const byPosition = isByPosition(query.trendsFilter ?? {})
  const hasAxes = rows.length > 1 && !isTotal(display) && !isStacked(display)
  if (rows.length === 0) return null
  return (
    <div role="group" aria-label="Look of each result" className="flex flex-col gap-2">
      <span className="text-muted">Colours and names</span>
      {rows.slice(0, MOST).map((index, position) => {
        const { color, customColor, label, hidden = false, yAxisPosition = 'auto' } = chosen[index]!
        const name = label || labels[index]!
        const change = (changes: Parameters<typeof customize>[3]) => onChange(customize(query, results, index, changes))
        return (
          <div key={keys[index]} className="flex items-center gap-2">
            <Menu trigger={<Button size="sm" variant="ghost" aria-label={`Colour of ${name}`} icon={<Swatch slot={slotOf(color) ?? position} {...colorLook(customColor)} />} />}>
              <MenuItem icon={<Swatch slot={position} />} onSelect={() => change({ color: undefined, customColor: undefined })}>
                Automatic
              </MenuItem>
              {COLOURS.map((colour, slot) => (
                <MenuItem key={colour} icon={<Swatch slot={slot} />} onSelect={() => change({ color: `preset-${slot + 1}`, customColor: undefined })}>
                  {colour}
                </MenuItem>
              ))}
            </Menu>
            {byPosition ? (
              <span className="min-w-0 flex-1 truncate">{name}</span>
            ) : (
              <div className="min-w-0 flex-1">
                <Input aria-label={`Name of ${labels[index]}`} placeholder={labels[index]} value={label ?? ''} onValueChange={(text) => change({ label: text || undefined })} />
              </div>
            )}
            {hasAxes && (
              <Select
                inline
                aria-label={`Axis of ${name}`}
                options={AXES}
                value={yAxisPosition}
                onChange={(value) => change({ yAxisPosition: value === 'auto' ? undefined : value })}
              />
            )}
            {rows.length > 1 && (
              <IconButton
                label={hidden ? `Show ${name}` : `Hide ${name}`}
                aria-pressed={hidden}
                icon={hidden ? <EyeOff size={14} aria-hidden /> : <Eye size={14} aria-hidden />}
                onClick={() => change({ hidden: hidden ? undefined : true })}
              />
            )}
          </div>
        )
      })}
      {rows.length > MOST && <p className="text-muted">Only the first {MOST} results can be changed here.</p>}
      {rows.length > 1 && (
        <Setting label="Looks belong to">
          <Select
            inline
            aria-label="What looks belong to"
            options={WAYS}
            value={byPosition ? 'position' : 'value'}
            onChange={(way) => onChange(customizeBy(query, results, way))}
          />
        </Setting>
      )}
    </div>
  )
}
