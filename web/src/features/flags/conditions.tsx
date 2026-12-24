import { useQuery } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, ChevronDown, ChevronRight, Copy, Ellipsis, Info, Plus, Trash2 } from 'lucide-react'
import { Fragment, useId, useState } from 'react'

import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { Dialog } from '@/components/dialog'
import { Field, Input, TextArea } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { useGroupTypes } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { DataTable } from '@/components/table'
import { Tooltip } from '@/components/tooltip'
import { PersonName } from '@/features/persons/person-card'
import { cx } from '@/lib/cx'
import { formatNumber } from '@/lib/format'
import { plainText } from '@/lib/plain-text'
import { useSettled } from '@/lib/use-settled'

import { type Condition, flagsKey, listReached, useReach } from './api'
import { Mark } from './lettermark'
import { everybody, groupOf, summarizeCondition, unreachable } from './model'

/** Names of whom a flag is for: "users" or, say, "companies". */
export function useAudience(teamId: number, groupType: number | null) {
  return useAudiences(teamId)(groupType)
}
export function useAudiences(teamId: number) {
  const types = useGroupTypes(teamId)
  return (groupType: number | null) => {
    if (groupType === null) return 'users'
    const type = types.data?.find(({ group_type_index }) => group_type_index === groupType)
    return (type?.name_plural ?? type?.group_type ?? 'groups').toLowerCase()
  }
}

/** Whom a condition fits, a moment after the last change. */
function useSettledReach(teamId: number, condition: Condition, groupType: number | null) {
  const settled = useSettled(JSON.stringify(condition.properties.filter(isComplete)))
  return useReach(teamId, { properties: JSON.parse(settled) as PropertyFilter[] }, groupType)
}

const shareOf = ({ rollout_percentage: share }: Condition) => (share === null ? 100 : Number.isNaN(share) ? 0 : Math.min(100, Math.max(0, share)))

/** How many a condition fits and how many of them get the flag, with the way to these people. */
export function Reach({ teamId, condition, groupType }: { teamId: number; condition: Condition; groupType: number | null }) {
  const audience = useAudience(teamId, groupType)
  const reach = useSettledReach(teamId, condition, groupType)
  const [showing, setShowing] = useState(false)
  if (reach.isError) {
    return (
      <p role="status" className="flex items-center gap-2 text-xs text-muted">
        Could not be counted: {reach.error.message}
        <Button size="sm" onClick={() => void reach.refetch()}>
          Retry
        </Button>
      </p>
    )
  }
  if (!reach.data) return <p className="text-xs text-muted">Counting {audience}…</p>
  const { affected, total } = reach.data
  const share = shareOf(condition)
  return (
    <div className="flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-muted">
      <span className="flex items-center gap-1">
        Filters match:{' '}
        <b className="font-semibold text-text">
          ~{formatNumber(affected)} {audience}
        </b>
        <Tooltip content={`An estimate, of ${formatNumber(total)} ${audience} that the project knows. People who come later can match as well.`}>
          <button type="button" aria-label="About this number" className="rounded-sm">
            <Info size={12} aria-hidden />
          </button>
        </Tooltip>
      </span>
      <span>
        Rollout will be to{' '}
        <b className="font-semibold text-text">
          ~{formatNumber(Math.floor((affected * share) / 100))} {audience}
        </b>{' '}
        - <b className="font-semibold text-text">{share}%</b>
      </span>
      <button type="button" className="rounded-sm text-accent hover:underline" onClick={() => setShowing(true)}>
        View matching {audience}
      </button>
      {showing && <Matching teamId={teamId} condition={condition} groupType={groupType} audience={audience} count={affected} onClose={() => setShowing(false)} />}
    </div>
  )
}

interface MatchingProps {
  teamId: number
  condition: Condition
  groupType: number | null
  audience: string
  count: number
  onClose: () => void
}

function Matching({ teamId, condition, groupType, audience, count, onClose }: MatchingProps) {
  const filters = { properties: condition.properties.filter(isComplete) }
  const found = useQuery({
    queryKey: [...flagsKey(teamId), 'matching', groupType, filters],
    queryFn: ({ signal }) => listReached(teamId, filters, groupType, signal),
  })
  const people = found.data?.people
  return (
    <Dialog
      open
      size="lg"
      onOpenChange={(open) => !open && onClose()}
      title={`Matching ${audience}`}
      description={
        people && people.length < count ? `The first ${people.length} of about ${formatNumber(count)}. The rollout decides who of them gets the flag.` : 'The rollout decides who of them gets the flag.'
      }
    >
      <DataTable
        label={`Matching ${audience}`}
        rows={people}
        rowKey={({ id }) => id}
        error={found.error}
        onRetry={() => void found.refetch()}
        empty={<p className="py-6 text-muted">Nobody matches now.</p>}
        columns={[
          {
            id: 'name',
            header: groupType === null ? 'Person' : 'Group',
            cell: ({ id, distinct_id: distinctId, properties }) =>
              groupType === null ? <PersonName person={{ id, distinctId, properties }} /> : plainText(properties.name ?? distinctId),
          },
          { id: 'id', header: groupType === null ? 'Distinct ID' : 'Key', cell: (row) => <code className="font-mono text-xs wrap-anywhere">{row.distinct_id}</code> },
        ]}
      />
    </Dialog>
  )
}

interface ConditionsEditorProps {
  teamId: number
  conditions: Condition[]
  onChange: (conditions: Condition[]) => void
  /** Of conditions that name none themselves. */
  groupType: number | null
  /** Keys that a condition can give to everybody it fits. */
  variants?: readonly string[]
  problems?: Record<number, string>
  readOnly?: boolean
  /** Shares go by device: only persons can be the target. */
  byDevice?: boolean
  /** Why no kind of group can be the target. */
  noGroups?: string | undefined
}

/** The release conditions as closed sets that open one by one. Somebody gets the flag if any of them fits. */
export function ConditionsEditor({
  teamId,
  conditions,
  onChange,
  groupType,
  variants = [],
  problems = {},
  readOnly = false,
  byDevice = false,
  noGroups,
}: ConditionsEditorProps) {
  // Sets have no id, so what is open moves along with them.
  const [open, setOpen] = useState<boolean[]>(() => conditions.map((_, index) => conditions.length === 1 && index === 0))
  const isOpen = (index: number) => open[index] === true || problems[index] !== undefined
  const lost = unreachable(conditions, groupType)
  const swap = <Item,>(list: Item[], from: number, to: number) => {
    const next = [...list]
    const [a, b] = [next[from], next[to]]
    if (a !== undefined && b !== undefined) [next[from], next[to]] = [b, a]
    return next
  }
  const states = conditions.map((_, index) => isOpen(index))
  const move = (from: number, to: number) => {
    onChange(swap(conditions, from, to))
    setOpen(swap(states, from, to))
  }
  if (readOnly) return <ConditionList teamId={teamId} conditions={conditions} groupType={groupType} />
  return (
    <div className="flex flex-col items-start gap-2">
      {conditions.length === 0 && (
        <div className="w-full">
          <Banner tone="warning">Without a condition set, nobody gets this flag.</Banner>
        </div>
      )}
      {conditions.length > 1 && (
        <div className="flex w-full justify-end gap-1">
          {states.includes(false) && (
            <Button size="sm" variant="ghost" onClick={() => setOpen(conditions.map(() => true))}>
              Expand all
            </Button>
          )}
          {states.includes(true) && (
            <Button size="sm" variant="ghost" onClick={() => setOpen(conditions.map(() => false))}>
              Collapse all
            </Button>
          )}
        </div>
      )}
      <ol className="flex w-full flex-col gap-2">
        {conditions.map((condition, index) => (
          <Fragment key={index}>
            {index > 0 && (
              <li role="presentation" className="text-center text-xs font-medium text-muted">
                or
              </li>
            )}
            <li>
              {lost.has(index) && (
                <div className="pb-1.5">
                  <Banner tone="warning">
                    <strong>Unreachable condition</strong> – A previous condition matches everybody at 100% rollout, so this one
                    changes nothing.
                  </Banner>
                </div>
              )}
              <div className="flex items-start gap-1.5">
                <ConditionSet
                  teamId={teamId}
                  index={index}
                  condition={condition}
                  isOpen={isOpen(index)}
                  onToggle={() => setOpen(states.with(index, !isOpen(index)))}
                  onChange={(next) => onChange(conditions.with(index, next))}
                  onDuplicate={() => {
                    onChange(conditions.toSpliced(index + 1, 0, structuredClone(condition)))
                    setOpen(states.toSpliced(index + 1, 0, true))
                  }}
                  {...(conditions.length > 1 && {
                    onRemove: () => {
                      onChange(conditions.toSpliced(index, 1))
                      setOpen(states.toSpliced(index, 1))
                    },
                  })}
                  groupType={groupOf(condition, groupType)}
                  variants={variants}
                  problem={problems[index]}
                  byDevice={byDevice}
                  noGroups={noGroups}
                />
                {conditions.length > 1 && (
                  <div className="flex w-7 shrink-0 flex-col">
                    {index > 0 && (
                      <IconButton size="sm" label={`Move condition set ${index + 1} up`} icon={<ArrowUp size={14} aria-hidden />} onClick={() => move(index, index - 1)} />
                    )}
                    {index < conditions.length - 1 && (
                      <IconButton size="sm" label={`Move condition set ${index + 1} down`} icon={<ArrowDown size={14} aria-hidden />} onClick={() => move(index, index + 1)} />
                    )}
                  </div>
                )}
              </div>
            </li>
          </Fragment>
        ))}
      </ol>
      <Button
        icon={<Plus size={14} aria-hidden />}
        onClick={() => {
          onChange([...conditions, everybody()])
          setOpen([...states, true])
        }}
      >
        Add condition set
      </Button>
    </div>
  )
}

interface ConditionSetProps {
  teamId: number
  index: number
  condition: Condition
  isOpen: boolean
  onToggle: () => void
  onChange: (condition: Condition) => void
  onDuplicate: () => void
  onRemove?: () => void
  groupType: number | null
  variants: readonly string[]
  problem: string | undefined
  byDevice: boolean
  noGroups: string | undefined
}

const NO_VARIANT = '\0'
const USERS = 'users'

function ConditionSet({
  teamId,
  index,
  condition,
  isOpen,
  onToggle,
  onChange,
  onDuplicate,
  onRemove,
  groupType,
  variants,
  problem,
  byDevice,
  noGroups,
}: ConditionSetProps) {
  const id = useId()
  const audience = useAudience(teamId, groupType)
  const types = useGroupTypes(teamId)
  const reach = useSettledReach(teamId, condition, groupType)
  const { properties, rollout_percentage: share, variant } = condition
  // A variant that is gone is still shown, so that it can be replaced.
  const choices = variant && !variants.includes(variant) ? [...variants, variant] : variants
  const facts = [
    `${Number.isNaN(share) ? '–' : (share ?? 100)}%`,
    variant,
    reach.data && `${formatNumber(Math.floor((reach.data.affected * shareOf(condition)) / 100))} ${audience}`,
  ].filter(Boolean)
  return (
    <section aria-label={`Condition set ${index + 1}`} className={cx('min-w-0 flex-1 rounded-md border bg-surface', problem === undefined ? 'border-line' : 'border-danger')}>
      <div className="relative flex items-center gap-2 px-2 py-1.5">
        <button
          type="button"
          aria-expanded={isOpen}
          onClick={onToggle}
          className="flex min-w-0 flex-1 items-center gap-2 rounded-sm text-left after:absolute after:inset-0"
        >
          <Mark>{index + 1}</Mark>
          <span className="min-w-0 truncate font-medium">{summarizeCondition(condition, audience)}</span>
        </button>
        <span className="shrink-0 text-xs text-muted">({facts.join(' · ')})</span>
        <span className="relative z-1 shrink-0">
          <Menu align="end" trigger={<IconButton size="sm" label={`Actions of condition set ${index + 1}`} icon={<Ellipsis size={14} aria-hidden />} />}>
            <MenuItem icon={<Copy size={14} aria-hidden />} onSelect={onDuplicate}>
              Duplicate condition set
            </MenuItem>
            {onRemove && (
              <MenuItem danger icon={<Trash2 size={14} aria-hidden />} onSelect={onRemove}>
                Remove condition set
              </MenuItem>
            )}
          </Menu>
        </span>
        {isOpen ? <ChevronDown size={16} aria-hidden className="shrink-0 text-muted" /> : <ChevronRight size={16} aria-hidden className="shrink-0 text-muted" />}
      </div>
      {isOpen && (
        <div className="flex flex-col gap-4 border-t border-line p-3">
          <Field label="Description" hideLabel>
            <TextArea
              rows={1}
              maxLength={600}
              placeholder="Description (optional)"
              value={condition.description ?? ''}
              onChange={(event) => onChange({ ...condition, description: event.target.value === '' ? null : event.target.value })}
            />
          </Field>
          {!byDevice && (types.data ?? []).length > 0 && (
            <div className="max-w-60">
              <Field label="Target by" {...(noGroups !== undefined && { hint: noGroups })}>
                <Select
                  options={[
                    { value: USERS, label: 'Users' },
                    ...(types.data ?? []).map((type) => ({
                      value: String(type.group_type_index),
                      label: type.name_plural ?? type.group_type,
                      disabled: noGroups !== undefined,
                    })),
                  ]}
                  value={groupType === null ? USERS : String(groupType)}
                  onChange={(next) =>
                    onChange({
                      ...condition,
                      aggregation_group_type_index: next === USERS ? null : Number(next),
                      // Filters on persons mean nothing for a group, and the other way round.
                      properties: properties.filter(({ type }) => type === 'flag'),
                    })
                  }
                />
              </Field>
            </div>
          )}
          <div className="flex flex-col gap-1.5">
            <span className="font-medium">Match filters</span>
            <PropertyFilterEditor
              teamId={teamId}
              filters={properties}
              onChange={(next) => onChange({ ...condition, properties: next })}
              types={groupType === null ? ['person', 'cohort', 'flag'] : ['group', 'flag']}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor={id} className="font-medium">
              Rollout percentage
            </label>
            <div className="flex items-start gap-4">
              <RolloutSlider value={shareOf(condition)} label={`Rollout of condition set ${index + 1}`} onChange={(rollout_percentage) => onChange({ ...condition, rollout_percentage })} />
              <Percentage id={id} value={share ?? 100} onChange={(rollout_percentage) => onChange({ ...condition, rollout_percentage })} />
            </div>
            {problem ? (
              <p role="alert" className="text-xs text-danger">
                {problem}
              </p>
            ) : (
              <Reach teamId={teamId} condition={condition} groupType={groupType} />
            )}
          </div>
          {choices.length > 0 && (
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-medium">Optional override</span>
              <span>Set variant for all {audience} in this set to</span>
              <Select
                inline
                aria-label="Variant of this condition set"
                options={[{ value: NO_VARIANT, label: 'By the shares' }, ...choices.map((key) => ({ value: key, label: key }))]}
                value={variant ?? NO_VARIANT}
                onChange={(next) => onChange({ ...condition, variant: next === NO_VARIANT ? null : next })}
              />
            </div>
          )}
        </div>
      )}
    </section>
  )
}

const TICKS = [0, 10, 25, 50, 75, 100]

function RolloutSlider({ value, label, onChange }: { value: number; label: string; onChange: (value: number) => void }) {
  return (
    <div className="min-w-0 flex-1">
      <input
        type="range"
        aria-label={label}
        min={0}
        max={100}
        step={1}
        value={value}
        onChange={(event) => onChange(Number(event.target.value))}
        className="h-8 w-full cursor-pointer accent-accent"
      />
      <div aria-hidden className="relative h-4 text-xs text-muted">
        {TICKS.map((tick) => (
          <button
            key={tick}
            type="button"
            tabIndex={-1}
            onClick={() => onChange(tick)}
            style={{ left: `${tick}%` }}
            className={cx('absolute hover:text-text', tick === 0 ? '' : tick === 100 ? '-translate-x-full' : '-translate-x-1/2')}
          >
            {tick}%
          </button>
        ))}
      </div>
    </div>
  )
}

/** Reports `NaN` for what is no number, so the form can say so. */
export function Percentage({ value, onChange, ...props }: { value: number; onChange: (value: number) => void; id?: string; 'aria-label'?: string }) {
  return (
    <span className="flex w-24 shrink-0 items-center gap-1">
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

/** The condition sets to read. */
export function ConditionList({ teamId, conditions, groupType, withReach = false }: { teamId: number; conditions: Condition[]; groupType: number | null; withReach?: boolean }) {
  const audienceOf = useAudiences(teamId)
  if (conditions.length === 0) return <Banner tone="warning">There are no condition sets, so nobody gets this flag.</Banner>
  return (
    <ol className="flex flex-col gap-2">
      {conditions.map((condition, index) => {
        const group = groupOf(condition, groupType)
        const { properties, description, rollout_percentage: share, variant } = condition
        return (
          <Fragment key={index}>
            {index > 0 && (
              <li role="presentation" className="text-center text-xs font-medium text-muted">
                OR
              </li>
            )}
            <li className="flex flex-col gap-1.5 rounded-md border border-line p-3">
              <div className="flex items-start gap-2">
                <Mark>{index + 1}</Mark>
                <span className="min-w-0 flex-1 font-medium wrap-anywhere">{summarizeCondition(condition, audienceOf(group))}</span>
                <span className="shrink-0 text-muted">
                  ({share ?? 100}%{variant && ` · ${variant}`})
                </span>
              </div>
              {description && properties.length > 0 && (
                <p className="pl-7 text-muted wrap-anywhere">{summarizeCondition({ ...condition, description: null }, audienceOf(group))}</p>
              )}
              {withReach && (
                <div className="pl-7">
                  <Reach teamId={teamId} condition={condition} groupType={group} />
                </div>
              )}
            </li>
          </Fragment>
        )
      })}
    </ol>
  )
}
