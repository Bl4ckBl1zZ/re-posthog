import { Plus, X } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'

import { type GoalLine, type InsightQuery, without } from './query'

export interface EditorProps {
  teamId: number
  query: InsightQuery
  onChange: (query: InsightQuery) => void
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

/** Whether persons or a kind of group go through a funnel. */
export function AggregationSetting({ teamId, query, onChange }: EditorProps) {
  const groups = useGroupTypes(teamId).data ?? []
  if (groups.length === 0) return null
  const options = [
    { value: 'person', label: 'Persons' },
    ...groups.map(({ group_type_index, group_type, name_plural }) => ({ value: String(group_type_index), label: name_plural ?? group_type })),
  ]
  return (
    <Setting label="Who">
      <Select
        inline
        aria-label="Who is counted"
        options={options}
        value={String(query.aggregation_group_type_index ?? 'person')}
        onChange={(value) => onChange(without({ ...query, aggregation_group_type_index: value === 'person' ? undefined : Number(value) }))}
      />
    </Setting>
  )
}
