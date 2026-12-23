import { Plus, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { Switch } from '@/components/switch'

import { type DrawnFilter, drawnLike, type GoalLine, type InsightQuery, type TrendsFilter, without } from './query'

export interface EditorProps {
  teamId: number
  query: InsightQuery
  onChange: (query: InsightQuery) => void
  /** What the query gave, if that is known. Some settings are about single results. */
  results?: unknown
}

/** One topic of the editor. */
export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="flex min-w-0 flex-col gap-2 border-b border-line py-4 first:pt-0 last:border-b-0 last:pb-0">
      <h2 className="font-medium">{title}</h2>
      {children}
    </section>
  )
}

/** A short setting: its name and the control beside it. */
export function Setting({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-2">
      <span className="min-w-28 text-muted">{label}</span>
      {children}
    </div>
  )
}

interface NumberBoxProps {
  label: string
  value: number | undefined
  onChange: (value: number | undefined) => void
  min?: number
  max?: number
  /** Allows an empty box, which gives `undefined`. */
  optional?: boolean
  whole?: boolean
  placeholder?: string
}

/** A box for a number. What is typed stays until it is a number that fits. */
export function NumberBox({ label, value, onChange, min, max, optional = false, whole = true, placeholder }: NumberBoxProps) {
  const [draft, setDraft] = useState<string | null>(null)
  const read = (text: string): number | undefined | null => {
    if (text.trim() === '') return optional ? undefined : null
    const number = Number(text)
    const fits = Number.isFinite(number) && number >= (min ?? -Infinity) && number <= (max ?? Infinity)
    return fits && (!whole || Number.isInteger(number)) ? number : null
  }
  return (
    <div className="w-24">
      <Input
        type="number"
        aria-label={label}
        aria-invalid={draft !== null && read(draft) === null ? true : undefined}
        value={draft ?? (value === undefined ? '' : String(value))}
        min={min}
        max={max}
        step={whole ? 1 : 'any'}
        {...(placeholder !== undefined && { placeholder })}
        onValueChange={(text) => {
          setDraft(text)
          const number = read(text)
          if (number !== null) onChange(number)
        }}
        onBlur={() => setDraft(null)}
      />
    </div>
  )
}

const LEVELS = [
  { value: 'all', label: 'All' },
  { value: 'dashboard_item', label: 'Of this insight' },
  { value: 'dashboard', label: 'Of its dashboards' },
  { value: 'project', label: 'Of the project' },
  { value: 'organization', label: 'Of the organisation' },
]

type NotesShown = Pick<TrendsFilter, 'showAnnotations' | 'annotationsScope'>

const PLACES = [
  { value: 'top', label: 'Above' },
  { value: 'bottom', label: 'Below' },
  { value: 'left', label: 'Left' },
  { value: 'right', label: 'Right' },
]

interface DrawingProps {
  filter: DrawnFilter
  /** Whether there are lines, which can be curves. */
  hasLines: boolean
  onChange: (next: Pick<DrawnFilter, 'showLegend' | 'legendPosition' | 'chartStyle'>) => void
}

/** The place of the legend, and the form of the lines. */
export function Drawing({ filter, hasLines, onChange }: DrawingProps) {
  const { smooth, legendPosition = 'top' } = drawnLike(filter)
  return (
    <>
      <Setting label="Legend">
        <Select inline aria-label="Place of the legend" options={PLACES} value={legendPosition} onChange={(place) => onChange({ showLegend: true, legendPosition: place })} />
      </Setting>
      {hasLines && (
        <Switch label="Smooth lines" checked={smooth} onChange={(on) => onChange({ chartStyle: { ...filter.chartStyle, curve: on ? 'smooth' : 'linear' } })} />
      )}
    </>
  )
}

export function Notes({ filter, onChange }: { filter: NotesShown; onChange: (next: NotesShown) => void }) {
  const isOn = filter.showAnnotations !== false
  return (
    <>
      <Switch label="Show annotations" checked={isOn} onChange={(on) => onChange({ showAnnotations: on ? undefined : false })} />
      {isOn && (
        <Setting label="Which ones">
          <Select inline aria-label="Which annotations" options={LEVELS} value={filter.annotationsScope ?? 'all'} onChange={(value) => onChange({ annotationsScope: value === 'all' ? undefined : value })} />
        </Setting>
      )}
    </>
  )
}

export function Goals({ goals, onChange }: { goals: GoalLine[]; onChange: (goals: GoalLine[]) => void }) {
  return (
    <>
      {goals.map((goal, index) => (
        <div key={index} className="flex items-center gap-2">
          <Input aria-label={`Name of goal ${index + 1}`} value={goal.label} onValueChange={(label) => onChange(goals.with(index, { ...goal, label }))} />
          <NumberBox label={`Value of goal ${index + 1}`} whole={false} value={goal.value} onChange={(value) => value !== undefined && onChange(goals.with(index, { ...goal, value }))} />
          <IconButton label={`Remove goal ${index + 1}`} icon={<X size={14} aria-hidden />} onClick={() => onChange(goals.toSpliced(index, 1))} />
        </div>
      ))}
      <div>
        <Button size="sm" variant="ghost" icon={<Plus size={14} aria-hidden />} onClick={() => onChange([...goals, { label: 'Goal', value: 100 }])}>
          Add goal line
        </Button>
      </div>
    </>
  )
}

interface AggregationSettingProps extends EditorProps {
  /** Other choices, such as sessions, and which of them is chosen. */
  others?: { value: string; label: string }[]
  other?: string | undefined
  onOther?: (value: string | undefined) => void
}

/** Whether persons, a kind of group or something else is counted. */
export function AggregationSetting({ teamId, query, onChange, others = [], other, onOther }: AggregationSettingProps) {
  const groups = useGroupTypes(teamId).data ?? []
  if (groups.length + others.length === 0) return null
  const group = query.aggregation_group_type_index ?? undefined
  const options = [
    { value: 'person', label: 'Persons' },
    ...others,
    ...groups.map(({ group_type_index, group_type, name_plural }) => ({ value: String(group_type_index), label: name_plural ?? group_type })),
  ]
  return (
    <Setting label="Who">
      <Select
        inline
        aria-label="Who is counted"
        options={options}
        value={String(group ?? other ?? 'person')}
        onChange={(value) => {
          if (others.some((item) => item.value === value)) return onOther?.(value)
          if (value === 'person' && onOther) return onOther(undefined)
          onChange(without({ ...query, aggregation_group_type_index: value === 'person' ? undefined : Number(value) }))
        }}
      />
    </Setting>
  )
}
