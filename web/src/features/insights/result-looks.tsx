import { Eye, EyeOff } from 'lucide-react'

import { breakdownLabel, type FunnelStep, type FunnelStepsResult, seriesKey, seriesLabels, type TrendResult } from '@/charts'
import { IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { Select, type SelectOption } from '@/components/select'
import { colorLook } from '@/features/sql/looks'

import { ColorMenu } from './color-menu'
import { chosenInFunnel, customizeFunnel } from './funnel-looks'
import { customizationsOf, customize, customizeBy, isByPosition, isStacked, lookFilter, shownAs, slotOf } from './looks'
import { Setting } from './parts'
import { type InsightQuery, isTotal } from './query'
import { useOwnColors } from './themes'

const AXES = [
  { value: 'auto', label: 'Auto' },
  { value: 'left', label: 'Left' },
  { value: 'right', label: 'Right' },
]

const WAYS: SelectOption<'value' | 'position'>[] = [
  { value: 'value', label: 'By name', description: 'The look stays with the series and value.' },
  { value: 'position', label: 'By rank', description: 'The first result always has the first look.' },
]

/** So many are enough to find what matters, and a breakdown can have hundreds. */
const MOST = 25

interface ResultLooksProps {
  query: InsightQuery
  onChange: (query: InsightQuery) => void
  /** Of this query, since names and values are only known from them. */
  results: readonly TrendResult[]
}

/** Colour, name and axis of each result, and which ones are hidden at first. */
export function ResultLooks({ query, onChange, results }: ResultLooksProps) {
  const chosen = customizationsOf(query, results)
  const hasOwnTheme = useOwnColors() !== undefined
  const labels = seriesLabels(results)
  const keys = results.map(seriesKey)
  // Two periods of a series look the same.
  const rows = [...new Set(keys)].map((key) => keys.indexOf(key))
  const display = shownAs(query)
  const byPosition = isByPosition(lookFilter(query))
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
            <ColorMenu name={name} slot={slotOf(color, hasOwnTheme) ?? position} color={colorLook(customColor).color} usual={position} onPick={(next) => change({ color: next, customColor: undefined })} />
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
        <Setting label="Color customization by">
          <Select
            inline
            aria-label="Color customization by"
            options={WAYS}
            value={byPosition ? 'position' : 'value'}
            onChange={(way) => onChange(customizeBy(query, results, way))}
          />
        </Setting>
      )}
    </div>
  )
}

interface FunnelLooksProps {
  query: InsightQuery
  onChange: (query: InsightQuery) => void
  results: FunnelStepsResult
}

/** The colour of each value of a funnel's breakdown. */
export function FunnelLooks({ query, onChange, results }: FunnelLooksProps) {
  const filter = query.funnelsFilter ?? {}
  const hasOwnTheme = useOwnColors() !== undefined
  const lists = (Array.isArray(results[0]) ? results : [results]) as Pick<FunnelStep, 'breakdown' | 'breakdown_value' | 'compare_label'>[][]
  const values = lists.flatMap((steps) => (steps[0] && steps[0].compare_label !== 'previous' ? [steps[0]] : []))
  if (values.length < 2) return null
  return (
    <div role="group" aria-label="Look of each result" className="flex flex-col gap-1">
      <span className="text-muted">Colours</span>
      {values.slice(0, MOST).map((value, position) => {
        const { color, customColor } = chosenInFunnel(filter, value)
        const name = breakdownLabel(value.breakdown ?? value.breakdown_value)
        return (
          <div key={position} className="flex items-center gap-2">
            <ColorMenu
              name={name}
              slot={slotOf(color, hasOwnTheme) ?? position}
              color={colorLook(customColor).color}
              usual={position}
              onPick={(next) => onChange({ ...query, funnelsFilter: customizeFunnel(filter, value, { color: next, customColor: undefined }) })}
            />
            <span className="min-w-0 truncate">{name}</span>
          </div>
        )
      })}
    </div>
  )
}
