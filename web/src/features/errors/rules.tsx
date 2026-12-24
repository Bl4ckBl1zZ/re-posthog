import { useQuery, useQueryClient } from '@tanstack/react-query'
import { ArrowDown, ArrowUp, FlaskConical, GripVertical, Plus, Trash2 } from 'lucide-react'
import { type DragEvent, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { describeFilter, isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { PickBox } from '@/components/switch'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { cx } from '@/lib/cx'
import { formatNumber, plural } from '@/lib/format'

import {
  type Assignee,
  deleteRule,
  deleteRules,
  orderRules,
  type Rule,
  type RuleBody,
  type RuleKind,
  rulesQuery,
  saveRule,
  SEVERITIES,
  type Severity,
  testRule,
} from './api'
import { SEVERITY_LABELS, toAssignee, useAssignees } from './parts'
import { SectionHead } from './section-head'

const KINDS: Record<RuleKind, { title: string; name: string; hint: string }> = {
  assignment_rules: {
    title: 'Auto assignment',
    name: 'assignment rule',
    hint: 'New issues that match get an assignee. The first rule that matches counts.',
  },
  grouping_rules: {
    title: 'Custom grouping',
    name: 'grouping rule',
    hint: 'Exceptions that match go into one issue, whatever their stack trace is. The first rule that matches counts.',
  },
  severity_rules: {
    title: 'Severity',
    name: 'severity rule',
    hint: 'New issues that match get a severity, unless the app sends one. The first rule that matches counts.',
  },
  tag_rules: {
    title: 'Tags',
    name: 'tag rule',
    hint: 'Issues get the tag when an exception matches, also when they are not new. All rules that match count.',
  },
  suppression_rules: {
    title: 'Suppression',
    name: 'suppression rule',
    hint: 'Exceptions that match are dropped before they are stored. They cannot be brought back.',
  },
}

/** The filters that the editor knows. Null for groups inside of groups, as PostHog can have them. */
function flatFilters({ filters }: Rule): { join: 'AND' | 'OR'; values: PropertyFilter[] } | null {
  const values = filters.values ?? []
  const isFlat = values.every((value) => typeof value === 'object' && value !== null && 'key' in value)
  return isFlat ? { join: filters.type === 'OR' ? 'OR' : 'AND', values: values as PropertyFilter[] } : null
}

type Mode = 'select' | 'reorder' | null

/** All rules of one kind, in the order in which they are tried. */
export function Rules({ kind }: { kind: RuleKind }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const query = rulesQuery(team.id, kind)
  const rules = useQuery(query)
  const [mode, setMode] = useState<Mode>(null)
  const [selected, setSelected] = useState<readonly string[]>([])
  /** The order while it is changed. */
  const [order, setOrder] = useState<readonly Rule[] | null>(null)
  const [dragged, setDragged] = useState<string | null>(null)
  const [deleting, setDeleting] = useState(false)
  const [editing, setEditing] = useState<Rule | 'new' | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: query.queryKey })
  const end = () => {
    setMode(null)
    setSelected([])
    setOrder(null)
    setDragged(null)
  }
  const saveOrder = useMutation({
    mutationFn: (ids: string[]) => orderRules(team.id, kind, ids),
    onSuccess: async () => {
      await refresh()
      end()
    },
    onError: (error) => toast.error('Could not save the order', error.message),
  })
  const remove = useMutation({
    mutationFn: () => deleteRules(team.id, kind, selected),
    onSuccess: async () => {
      await refresh()
      setDeleting(false)
      toast.success(`${plural(selected.length, 'rule')} deleted`)
      end()
    },
  })
  const { title, name, hint } = KINDS[kind]
  const saved = rules.data
  const list = order ?? saved
  const move = (id: string, to: number) => {
    const now = list ?? []
    const from = now.findIndex((rule) => rule.id === id)
    const rule = now[from]
    if (!rule || to < 0 || to >= now.length || to === from) return
    setOrder(now.toSpliced(from, 1).toSpliced(to, 0, rule))
  }
  const finish = () => {
    if (!order) return end()
    saveOrder.mutate(order.map(({ id }) => id))
  }
  const isAll = selected.length > 0 && selected.length === saved?.length

  return (
    <>
      <SectionHead title={title}>{hint}</SectionHead>
      {rules.error && !saved ? (
        <ErrorState error={rules.error} onRetry={() => void rules.refetch()} />
      ) : !list ? (
        <LoadingState />
      ) : (
        <>
          <div className="mb-2 flex min-h-8 flex-wrap items-center gap-2">
            <span className="text-muted">{mode === 'select' ? `${selected.length} selected` : plural(list.length, 'rule')}</span>
            <span className="flex-1" />
            {mode === 'select' ? (
              <>
                <Button size="sm" onClick={() => setSelected(isAll ? [] : list.map(({ id }) => id))}>
                  {isAll ? 'Deselect all' : 'Select all'}
                </Button>
                <Button size="sm" onClick={end}>
                  Cancel
                </Button>
                <Button
                  size="sm"
                  variant="danger"
                  icon={<Trash2 size={14} aria-hidden />}
                  disabled={selected.length === 0}
                  onClick={() => setDeleting(true)}
                >
                  Delete{selected.length > 0 && ` ${selected.length}`}
                </Button>
              </>
            ) : mode === 'reorder' ? (
              <>
                <Button size="sm" onClick={end} disabled={saveOrder.isPending}>
                  Cancel
                </Button>
                <Button size="sm" variant="primary" loading={saveOrder.isPending} onClick={finish}>
                  Finish reordering
                </Button>
              </>
            ) : (
              <>
                {list.length > 0 && (
                  <Button size="sm" onClick={() => setMode('select')}>
                    Select
                  </Button>
                )}
                {list.length > 1 && (
                  <Button size="sm" onClick={() => setMode('reorder')}>
                    Reorder
                  </Button>
                )}
                <Button size="sm" variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setEditing('new')}>
                  Add rule
                </Button>
              </>
            )}
          </div>
          {list.length === 0 ? (
            <div className="rounded-lg border border-dashed border-line">
              <EmptyState title="No rules yet">{hint}</EmptyState>
            </div>
          ) : (
            <ol aria-label={`${title} rules`} className="flex flex-col gap-2">
              {list.map((rule, index) => (
                <li
                  key={rule.id}
                  {...(mode === 'reorder' && {
                    draggable: true,
                    onDragStart: (event: DragEvent) => {
                      event.dataTransfer.effectAllowed = 'move'
                      setDragged(rule.id)
                    },
                    onDragOver: (event: DragEvent) => {
                      event.preventDefault()
                      if (dragged !== null) move(dragged, index)
                    },
                    onDrop: (event: DragEvent) => event.preventDefault(),
                    onDragEnd: () => setDragged(null),
                  })}
                  className={cx('flex items-center gap-2', mode === 'reorder' && 'cursor-grab', dragged === rule.id && 'opacity-50')}
                >
                  {mode === 'select' && (
                    <PickBox
                      label={`Select rule ${index + 1}`}
                      checked={selected.includes(rule.id)}
                      onChange={(on) => setSelected(on ? [...selected, rule.id] : selected.filter((id) => id !== rule.id))}
                    />
                  )}
                  {mode === 'reorder' && (
                    <span className="flex shrink-0 items-center">
                      <GripVertical size={16} className="text-muted" aria-hidden />
                      <IconButton
                        size="sm"
                        label={`Move rule ${index + 1} up`}
                        icon={<ArrowUp size={14} aria-hidden />}
                        disabled={index === 0}
                        onClick={() => move(rule.id, index - 1)}
                      />
                      <IconButton
                        size="sm"
                        label={`Move rule ${index + 1} down`}
                        icon={<ArrowDown size={14} aria-hidden />}
                        disabled={index === list.length - 1}
                        onClick={() => move(rule.id, index + 1)}
                      />
                    </span>
                  )}
                  <RuleCard kind={kind} rule={rule} number={index + 1} onOpen={mode === null ? () => setEditing(rule) : undefined} />
                </li>
              ))}
            </ol>
          )}
        </>
      )}
      <Dialog
        open={editing !== null}
        onOpenChange={() => setEditing(null)}
        size="lg"
        title={editing === 'new' ? `New ${name}` : `Edit ${name}`}
      >
        {editing !== null && (
          <RuleForm
            kind={kind}
            rule={editing === 'new' ? null : editing}
            onClose={() => setEditing(null)}
            onSaved={async () => {
              await refresh()
              setEditing(null)
            }}
          />
        )}
      </Dialog>
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title={selected.length === 1 ? 'Delete this rule?' : `Delete ${selected.length} rules?`}
        confirmLabel={selected.length === 1 ? 'Delete rule' : 'Delete rules'}
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        New exceptions are not checked by them any more. Issues and stored exceptions stay as they are.
      </ConfirmDialog>
    </>
  )
}

interface RuleCardProps {
  kind: RuleKind
  rule: Rule
  number: number
  onOpen: (() => void) | undefined
}

/** What a rule looks for, and what it does. A click opens it. */
function RuleCard({ kind, rule, number, onOpen }: RuleCardProps) {
  const { nameOf } = useAssignees()
  const flat = flatFilters(rule)
  const canOpen = onOpen !== undefined && flat !== null
  const effect =
    kind === 'assignment_rules' || (kind === 'grouping_rules' && rule.assignee !== null)
      ? `Assign to ${nameOf(rule.assignee)}`
      : kind === 'grouping_rules'
        ? 'Group into one issue'
        : kind === 'severity_rules'
          ? `Set severity ${rule.severity ? SEVERITY_LABELS[rule.severity] : 'None'}`
          : kind === 'tag_rules'
            ? `Add tag ${rule.tag ?? ''}`
            : rule.sampling_rate < 1
              ? `Drop ${Math.round(rule.sampling_rate * 100)}%`
              : 'Drop all'
  const wasChanged = Date.parse(rule.updated_at) - Date.parse(rule.created_at) > 1000
  return (
    <div
      className={cx(
        'relative flex min-w-0 flex-1 flex-col gap-2 rounded-lg border border-line bg-surface px-3 py-2',
        canOpen && 'hover:border-control hover:bg-sunken/60',
      )}
    >
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        {canOpen ? (
          <button type="button" onClick={onOpen} className="rounded-sm font-medium after:absolute after:inset-0">
            <span className="sr-only">Edit rule {number}: </span>
            {flat?.join === 'OR' ? 'Match any' : 'Match all'}
          </button>
        ) : (
          <span className="font-medium">{flat?.join === 'OR' ? 'Match any' : 'Match all'}</span>
        )}
        <span aria-hidden className="text-muted">
          →
        </span>
        <span className="min-w-0 wrap-anywhere">{effect}</span>
        <span className="ml-auto text-xs text-muted">
          {wasChanged ? 'Updated' : 'Created'} <TimeAgo value={wasChanged ? rule.updated_at : rule.created_at} />
        </span>
      </div>
      {flat ? (
        <ul aria-label="Conditions" className="flex flex-wrap gap-1">
          {flat.values.map((filter, index) => (
            <li key={index} className="max-w-full rounded-md bg-sunken px-2 py-0.5 text-xs wrap-anywhere">
              {describeFilter(filter)}
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-xs text-muted">Groups inside of groups, made in PostHog. This page can only move and delete them.</p>
      )}
      {rule.description && <p className="text-xs text-muted wrap-anywhere">{rule.description}</p>}
    </div>
  )
}

const JOINS = [
  { value: 'AND', label: 'All' },
  { value: 'OR', label: 'Any' },
] as const
const TEST_TIMES = [
  { value: '-7d', label: 'Last 7 days' },
  { value: '-30d', label: 'Last 30 days' },
  { value: '-90d', label: 'Last 90 days' },
] as const

interface RuleFormProps {
  kind: RuleKind
  rule: Rule | null
  onClose: () => void
  onSaved: () => Promise<void>
}

function RuleForm({ kind, rule, onClose, onSaved }: RuleFormProps) {
  const { team } = useCurrentProject()
  const { options } = useAssignees()
  const start = rule && flatFilters(rule)
  const [join, setJoin] = useState<'AND' | 'OR'>(start?.join ?? 'AND')
  const [filters, setFilters] = useState<PropertyFilter[]>(start?.values ?? [])
  const [description, setDescription] = useState(rule?.description ?? '')
  const [assignee, setAssignee] = useState<Assignee | null>(rule?.assignee ?? null)
  const [percent, setPercent] = useState(String(Math.round((rule?.sampling_rate ?? 1) * 100)))
  const [severity, setSeverity] = useState<Severity>(rule?.severity ?? 'high')
  const [tag, setTag] = useState(rule?.tag ?? '')
  const [time, setTime] = useState<(typeof TEST_TIMES)[number]['value']>('-7d')
  // The first click asks, the second one deletes.
  const [isSure, setSure] = useState(false)
  const hasAssignee = kind === 'grouping_rules' || kind === 'assignment_rules'
  const save = useMutation({
    mutationFn: (body: RuleBody) => saveRule(team.id, kind, rule?.id ?? null, body),
    onSuccess: onSaved,
  })
  const remove = useMutation({
    mutationFn: () => deleteRule(team.id, kind, rule?.id ?? ''),
    onSuccess: onSaved,
  })
  const test = useMutation({
    mutationFn: () => testRule(team.id, kind, { type: join, values: filters }, time),
  })
  const isTestable = filters.length > 0 && filters.every(isComplete)
  const share = /^\d{1,3}$/.test(percent) && Number(percent) >= 1 && Number(percent) <= 100 ? Number(percent) / 100 : null
  const isValid =
    isTestable &&
    (kind !== 'assignment_rules' || assignee !== null) &&
    (kind !== 'tag_rules' || tag.trim() !== '') &&
    (kind !== 'suppression_rules' || share !== null)
  const error = save.error ?? remove.error ?? test.error
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (!isValid) return
        save.mutate({
          filters: { type: join, values: filters },
          description,
          ...(hasAssignee && { assignee }),
          ...(kind === 'severity_rules' && { severity }),
          ...(kind === 'tag_rules' && { tag: tag.trim() }),
          ...(kind === 'suppression_rules' && { sampling_rate: share ?? 1 }),
        })
      }}
    >
      <div className="flex flex-wrap items-center gap-2">
        Match
        <Select inline aria-label="Match" options={JOINS} value={join} onChange={setJoin} />
        of these conditions:
      </div>
      <PropertyFilterEditor
        teamId={team.id}
        types={['event']}
        join={join}
        filters={filters}
        onChange={(next) => {
          setFilters(next)
          test.reset()
        }}
        addLabel="Add condition"
        eventNames={['$exception']}
      />
      {kind === 'severity_rules' && (
        <Field label="Severity">
          <Select
            options={SEVERITIES.map((value) => ({ value, label: SEVERITY_LABELS[value] }))}
            value={severity}
            onChange={setSeverity}
          />
        </Field>
      )}
      {kind === 'tag_rules' && <TextField label="Tag" value={tag} onValueChange={setTag} maxLength={128} />}
      {hasAssignee && (
        <Field label="Assign to" hint={kind === 'grouping_rules' ? 'Optional, for the issue of this rule' : undefined}>
          <Select
            options={[{ value: '', label: 'Nobody' }, ...options]}
            value={assignee === null ? '' : String(assignee.id)}
            onChange={(next) => setAssignee(toAssignee(next))}
          />
        </Field>
      )}
      {kind === 'suppression_rules' && (
        <TextField
          label="Share to drop, in percent"
          inputMode="numeric"
          value={percent}
          onValueChange={setPercent}
          hint="100 drops all of them. With less, a part still arrives, chosen by chance."
        />
      )}
      <TextField label="Description" hint="Optional, for others who read the list" value={description} onValueChange={setDescription} maxLength={1000} />
      {test.data && (
        <Banner tone={test.data.exceptions === 0 ? 'warning' : 'info'}>
          {test.data.exceptions === 0
            ? 'No stored exception of this time fits.'
            : `Fits ${plural(test.data.exceptions, 'exception')} in ${plural(test.data.issues, 'issue')} of this time.`}
          {kind === 'suppression_rules' &&
            share !== null &&
            share < 1 &&
            test.data.exceptions > 0 &&
            ` It would have dropped about ${formatNumber(Math.round(test.data.exceptions * share))} of ${formatNumber(test.data.exceptions)}.`}
        </Banner>
      )}
      {error && <Banner tone="danger">{error.message}</Banner>}
      <div className="mt-1 flex flex-wrap items-center gap-2">
        {rule && (
          <Button
            variant={isSure ? 'danger' : 'secondary'}
            icon={<Trash2 size={14} aria-hidden />}
            loading={remove.isPending}
            onClick={() => (isSure ? remove.mutate() : setSure(true))}
            onBlur={() => setSure(false)}
          >
            {isSure ? 'Click again to delete' : 'Delete'}
          </Button>
        )}
        <Button icon={<FlaskConical size={14} aria-hidden />} disabled={!isTestable} loading={test.isPending} onClick={() => test.mutate()}>
          Test rule
        </Button>
        <Select
          inline
          aria-label="Time to test"
          options={TEST_TIMES}
          value={time}
          onChange={(next) => {
            setTime(next)
            test.reset()
          }}
        />
        <span className="flex-1" />
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={!isValid} loading={save.isPending}>
          Save
        </Button>
      </div>
    </form>
  )
}
