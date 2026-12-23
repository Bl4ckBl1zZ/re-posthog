import { ArrowDown, ArrowUp, Copy, Plus, Trash2 } from 'lucide-react'
import { useId } from 'react'

import { Button, IconButton } from '@/components/button'
import { Input } from '@/components/field'
import { isComplete, PropertyFilterEditor } from '@/components/property-filter'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { type Condition, useReach } from './api'
import { everybody } from './model'

/** Names of whom a flag is for: "people" or, say, "companies". */
export function useAudience(teamId: number, groupType: number | null) {
  const types = useGroupTypes(teamId)
  if (groupType === null) return 'people'
  const type = types.data?.find(({ group_type_index }) => group_type_index === groupType)
  return (type?.name_plural ?? type?.group_type ?? 'groups').toLowerCase()
}

/** Counts whom a condition fits, a moment after the last change. */
export function Reach({ teamId, condition, groupType }: { teamId: number; condition: Condition; groupType: number | null }) {
  const audience = useAudience(teamId, groupType)
  const settled = useSettled(JSON.stringify(condition.properties.filter(isComplete)))
  const reach = useReach(teamId, { properties: JSON.parse(settled) as Condition['properties'] }, groupType)
  if (reach.isError) return <span className="text-xs text-muted">Could not be counted: {reach.error.message}</span>
  if (!reach.data) return <span className="text-xs text-muted">Counting…</span>
  const { affected, total } = reach.data
  const share = total === 0 ? 0 : (affected / total) * 100
  const released = Math.round((affected * (condition.rollout_percentage ?? 100)) / 100)
  return (
    <span className="text-xs text-muted">
      Fits about {formatNumber(affected)} of {formatNumber(total)} {audience} ({share.toFixed(share < 10 ? 1 : 0)}%). About{' '}
      {formatNumber(released)} get it.
    </span>
  )
}

interface ConditionsEditorProps {
  teamId: number
  conditions: Condition[]
  onChange: (conditions: Condition[]) => void
  groupType: number | null
  /** Keys that a condition can give to everybody it fits. */
  variants?: readonly string[]
  problems?: Record<number, string>
}

/** The release conditions. Somebody gets the flag if any of them fits. */
export function ConditionsEditor({ teamId, conditions, onChange, groupType, variants = [], problems = {} }: ConditionsEditorProps) {
  const move = (from: number, to: number) => {
    const item = conditions[from]
    if (item) onChange(conditions.toSpliced(from, 1).toSpliced(to, 0, item))
  }
  return (
    <div className="flex flex-col items-start gap-3">
      {conditions.length === 0 && <p className="text-muted">Without a condition, nobody gets this flag.</p>}
      <ol className="flex w-full flex-col gap-3">
        {conditions.map((condition, index) => (
          <li key={index} className="rounded-md border border-line">
            <div className="flex items-center gap-1 border-b border-line py-1 pr-1 pl-3">
              <h3 className="flex-1 text-xs font-medium text-muted">
                {index === 0 ? 'Condition 1' : `Or condition ${index + 1}`}
              </h3>
              {conditions.length > 1 && (
                <>
                  <IconButton
                    size="sm"
                    label={`Move condition ${index + 1} up`}
                    icon={<ArrowUp size={14} aria-hidden />}
                    disabled={index === 0}
                    onClick={() => move(index, index - 1)}
                  />
                  <IconButton
                    size="sm"
                    label={`Move condition ${index + 1} down`}
                    icon={<ArrowDown size={14} aria-hidden />}
                    disabled={index === conditions.length - 1}
                    onClick={() => move(index, index + 1)}
                  />
                </>
              )}
              <IconButton
                size="sm"
                label={`Copy condition ${index + 1}`}
                icon={<Copy size={14} aria-hidden />}
                onClick={() => onChange(conditions.toSpliced(index + 1, 0, structuredClone(condition)))}
              />
              <IconButton
                size="sm"
                label={`Remove condition ${index + 1}`}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => onChange(conditions.toSpliced(index, 1))}
              />
            </div>
            <ConditionEditor
              teamId={teamId}
              condition={condition}
              onChange={(next) => onChange(conditions.with(index, next))}
              // A condition can be for another kind of group than the flag.
              groupType={condition.aggregation_group_type_index ?? groupType}
              variants={variants}
              problem={problems[index]}
            />
          </li>
        ))}
      </ol>
      <Button size="sm" icon={<Plus size={14} aria-hidden />} onClick={() => onChange([...conditions, everybody()])}>
        Add condition
      </Button>
    </div>
  )
}

interface ConditionEditorProps {
  teamId: number
  condition: Condition
  onChange: (condition: Condition) => void
  groupType: number | null
  variants: readonly string[]
  problem: string | undefined
}

const NO_VARIANT = '\0'

function ConditionEditor({ teamId, condition, onChange, groupType, variants, problem }: ConditionEditorProps) {
  const id = useId()
  const audience = useAudience(teamId, groupType)
  const { properties, rollout_percentage: share, variant } = condition
  // A variant that is gone is still shown, so that it can be replaced.
  const choices = variant && !variants.includes(variant) ? [...variants, variant] : variants
  return (
    <div className="flex flex-col gap-3 p-3">
      {properties.length === 0 && <p>All {audience}, or those that fit these filters:</p>}
      <PropertyFilterEditor
        teamId={teamId}
        filters={properties}
        onChange={(next) => onChange({ ...condition, properties: next })}
        types={groupType === null ? ['person', 'cohort', 'flag'] : ['group', 'flag']}
      />
      <div className="flex flex-wrap items-center gap-2">
        <label htmlFor={id}>Release to</label>
        <Percentage
          id={id}
          value={share ?? 100}
          onChange={(rollout_percentage) => onChange({ ...condition, rollout_percentage })}
        />
        <span>of them</span>
        {choices.length > 0 && (
          <>
            <span>with</span>
            <Select
              inline
              aria-label="Variant of this condition"
              options={[
                { value: NO_VARIANT, label: 'the shares of the variants' },
                ...choices.map((key) => ({ value: key, label: `always ${key}` })),
              ]}
              value={variant ?? NO_VARIANT}
              onChange={(next) => onChange({ ...condition, variant: next === NO_VARIANT ? null : next })}
            />
          </>
        )}
      </div>
      {problem ? (
        <p role="alert" className="text-xs text-danger">
          {problem}
        </p>
      ) : (
        <Reach teamId={teamId} condition={condition} groupType={groupType} />
      )}
    </div>
  )
}

/** Reports `NaN` for what is no number, so the form can say so. */
export function Percentage({ value, onChange, ...props }: { value: number; onChange: (value: number) => void; id?: string; 'aria-label'?: string }) {
  return (
    <span className="flex w-24 items-center gap-1">
      <Input
        {...props}
        type="number"
        min={0}
        max={100}
        step="any"
        value={Number.isNaN(value) ? '' : String(value)}
        onValueChange={(text) => onChange(text === '' ? NaN : Number(text))}
      />
      %
    </span>
  )
}
