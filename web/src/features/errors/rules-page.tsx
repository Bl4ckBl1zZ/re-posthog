import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ArrowDown, ArrowUp, Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { PageHeader, Panel } from '@/components/page'
import { describeFilter, isComplete, type PropertyFilter, PropertyFilterEditor } from '@/components/property-filter'
import { Select } from '@/components/select'
import { EmptyState, ErrorState, LoadingState } from '@/components/states'
import { Tabs } from '@/components/tabs'
import { toast } from '@/components/toast'

import {
  type Assignee,
  deleteRule,
  orderRules,
  type Rule,
  RULE_KINDS,
  type RuleBody,
  type RuleKind,
  rulesQuery,
  saveRule,
  saveSpikes,
  SEVERITIES,
  type Severity,
  type SpikeSettings,
  spikesQuery,
} from './api'
import { ErrorPages, SEVERITY_LABELS, toAssignee, useAssignees } from './parts'

const route = getRouteApi('/signed-in/project/$teamId/error_tracking/rules')

const KINDS: Record<RuleKind, { label: string; hint: string; effect: string }> = {
  grouping_rules: {
    label: 'Grouping',
    hint: 'Exceptions that match go into one issue, whatever their stack trace is. The first rule that matches counts.',
    effect: 'One issue',
  },
  assignment_rules: {
    label: 'Assignment',
    hint: 'New issues that match get an assignee. The first rule that matches counts.',
    effect: 'Assign',
  },
  severity_rules: {
    label: 'Severity',
    hint: 'New issues that match get a severity, unless the app sends one. The first rule that matches counts.',
    effect: 'Severity',
  },
  tag_rules: {
    label: 'Tags',
    hint: 'Issues get the tag when an exception matches, also when they are not new. All rules that match count.',
    effect: 'Tag',
  },
  suppression_rules: {
    label: 'Suppression',
    hint: 'Exceptions that match are dropped before they are stored. They cannot be brought back.',
    effect: 'Drop',
  },
}

export function RulesPage() {
  const { kind = 'grouping_rules' } = route.useSearch()
  const navigate = route.useNavigate()
  return (
    <>
      <PageHeader
        title="Error tracking rules"
        description="What happens with new exceptions as they arrive. Stored ones do not change."
      />
      <ErrorPages />
      <Tabs
        label="Kind of rule"
        value={kind}
        onChange={(next) => void navigate({ search: { kind: next }, replace: true })}
        tabs={[
          ...RULE_KINDS.map((value) => ({ value, label: KINDS[value].label, content: <Rules kind={value} /> })),
          { value: 'spikes' as const, label: 'Spikes', content: <Spikes /> },
        ]}
      />
    </>
  )
}

/** The filters that the editor knows. Null for groups inside of groups, as PostHog can have them. */
function flatFilters({ filters }: Rule): { join: 'AND' | 'OR'; values: PropertyFilter[] } | null {
  const values = filters.values ?? []
  const isFlat = values.every((value) => typeof value === 'object' && value !== null && 'key' in value)
  return isFlat ? { join: filters.type === 'OR' ? 'OR' : 'AND', values: values as PropertyFilter[] } : null
}

function describe(rule: Rule): string {
  const flat = flatFilters(rule)
  if (!flat) return 'Several groups of conditions'
  return flat.values.map(describeFilter).join(flat.join === 'OR' ? ' or ' : ' and ')
}

function Rules({ kind }: { kind: RuleKind }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const { nameOf } = useAssignees()
  const query = rulesQuery(team.id, kind)
  const rules = useQuery(query)
  const [editing, setEditing] = useState<Rule | 'new' | null>(null)
  const [deleting, setDeleting] = useState<Rule | null>(null)
  const refresh = () => client.invalidateQueries({ queryKey: query.queryKey })
  const move = useMutation({
    mutationFn: (ids: string[]) => orderRules(team.id, kind, ids),
    onSuccess: refresh,
    onError: (error) => toast.error('Could not move the rule', error.message),
  })
  const remove = useMutation({
    mutationFn: (rule: Rule) => deleteRule(team.id, kind, rule.id),
    onSuccess: async () => {
      await refresh()
      setDeleting(null)
    },
  })
  const list = rules.data
  const swap = (index: number, other: number) => {
    const ids = (list ?? []).map(({ id }) => id)
    const [moved] = ids.splice(index, 1)
    if (moved !== undefined) move.mutate(ids.toSpliced(other, 0, moved))
  }
  const { label, hint, effect } = KINDS[kind]
  return (
    <Panel
      flush
      title={`${label} rules`}
      description={hint}
      actions={
        <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setEditing('new')}>
          Add rule
        </Button>
      }
    >
      {rules.error && !list ? (
        <ErrorState error={rules.error} onRetry={() => void rules.refetch()} />
      ) : !list ? (
        <LoadingState />
      ) : list.length === 0 ? (
        <EmptyState title="No rules yet" />
      ) : (
        <ol>
          {list.map((rule, index) => (
            <li key={rule.id} className="flex flex-wrap items-center gap-2 border-b border-line px-4 py-2 last:border-b-0">
              <div className="min-w-0 flex-1 basis-60">
                <p className="wrap-anywhere">{describe(rule)}</p>
                <p className="text-xs text-muted">
                  {effect}
                  {kind === 'assignment_rules' && ` to ${nameOf(rule.assignee)}`}
                  {rule.severity && ` ${SEVERITY_LABELS[rule.severity]}`}
                  {rule.tag && ` ${rule.tag}`}
                  {kind === 'suppression_rules' &&
                    rule.sampling_rate < 1 &&
                    ` ${Math.round(rule.sampling_rate * 100)}% of them`}
                  {rule.description && ` · ${rule.description}`}
                </p>
              </div>
              <IconButton
                label="Move up"
                icon={<ArrowUp size={14} aria-hidden />}
                disabled={index === 0 || move.isPending}
                onClick={() => swap(index, index - 1)}
              />
              <IconButton
                label="Move down"
                icon={<ArrowDown size={14} aria-hidden />}
                disabled={index === list.length - 1 || move.isPending}
                onClick={() => swap(index, index + 1)}
              />
              <IconButton
                label="Edit rule"
                icon={<Pencil size={14} aria-hidden />}
                disabled={flatFilters(rule) === null}
                onClick={() => setEditing(rule)}
              />
              <IconButton
                label="Delete rule"
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => setDeleting(rule)}
              />
            </li>
          ))}
        </ol>
      )}
      <Dialog
        open={editing !== null}
        onOpenChange={() => setEditing(null)}
        size="lg"
        title={editing === 'new' ? 'New rule' : 'Edit rule'}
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
        open={deleting !== null}
        onOpenChange={() => setDeleting(null)}
        title="Delete this rule?"
        confirmLabel="Delete rule"
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        It ends for new exceptions. Issues and stored exceptions stay as they are.
      </ConfirmDialog>
    </Panel>
  )
}

const JOINS = [
  { value: 'AND', label: 'All conditions match' },
  { value: 'OR', label: 'Any condition matches' },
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
  const hasAssignee = kind === 'grouping_rules' || kind === 'assignment_rules'
  const save = useMutation({
    mutationFn: (body: RuleBody) => saveRule(team.id, kind, rule?.id ?? null, body),
    onSuccess: onSaved,
  })
  const isValid =
    filters.length > 0 &&
    filters.every(isComplete) &&
    (kind !== 'assignment_rules' || assignee !== null) &&
    (kind !== 'tag_rules' || tag.trim() !== '') &&
    (kind !== 'suppression_rules' || (/^\d{1,3}$/.test(percent) && Number(percent) >= 1 && Number(percent) <= 100))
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
          ...(kind === 'tag_rules' && { tag }),
          ...(kind === 'suppression_rules' && { sampling_rate: Number(percent) / 100 }),
        })
      }}
    >
      <Select inline aria-label="Match" options={JOINS} value={join} onChange={setJoin} />
      <PropertyFilterEditor
        teamId={team.id}
        types={['event']}
        join={join}
        filters={filters}
        onChange={setFilters}
        addLabel="Add condition"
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
        <Field label="Assignee" hint={kind === 'grouping_rules' ? 'Optional, for the issue of this rule' : undefined}>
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
          hint="100 drops all of them"
        />
      )}
      <TextField label="Description" value={description} onValueChange={setDescription} />
      {save.error && <Banner tone="danger">{save.error.message}</Banner>}
      <DialogActions>
        <Button onClick={onClose}>Cancel</Button>
        <Button type="submit" variant="primary" disabled={!isValid} loading={save.isPending}>
          Save rule
        </Button>
      </DialogActions>
    </form>
  )
}

function Spikes() {
  const { team } = useCurrentProject()
  const settings = useQuery(spikesQuery(team.id))
  return (
    <Panel
      title="Spikes"
      description="Compares the last five minutes of an issue with the average of the hour before. Destinations can send a message about it."
    >
      {settings.data ? (
        <SpikesForm start={settings.data} />
      ) : settings.error ? (
        <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
      ) : (
        <LoadingState />
      )}
    </Panel>
  )
}

const SPIKE_FIELDS = [
  { name: 'multiplier', label: 'Times more often than usual', least: 1, most: 1000 },
  { name: 'threshold', label: 'At least this many in five minutes', least: 1, most: 1_000_000 },
  { name: 'snooze_duration_minutes', label: 'Minutes until the next message about the issue', least: 5, most: 10_080 },
] as const

function SpikesForm({ start }: { start: SpikeSettings }) {
  const { team } = useCurrentProject()
  const client = useQueryClient()
  const [values, setValues] = useState({
    multiplier: String(start.multiplier),
    threshold: String(start.threshold),
    snooze_duration_minutes: String(start.snooze_duration_minutes),
  })
  const save = useMutation({
    mutationFn: (body: SpikeSettings) => saveSpikes(team.id, body),
    onSuccess: (saved) => {
      client.setQueryData(spikesQuery(team.id).queryKey, saved)
      toast.success('Saved')
    },
  })
  const isValid = SPIKE_FIELDS.every(
    ({ name, least, most }) =>
      /^\d{1,7}$/.test(values[name]) && Number(values[name]) >= least && Number(values[name]) <= most,
  )
  return (
    <form
      className="flex max-w-sm flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault()
        if (!isValid) return
        save.mutate({
          multiplier: Number(values.multiplier),
          threshold: Number(values.threshold),
          snooze_duration_minutes: Number(values.snooze_duration_minutes),
        })
      }}
    >
      {SPIKE_FIELDS.map(({ name, label }) => (
        <TextField
          key={name}
          label={label}
          inputMode="numeric"
          value={values[name]}
          onValueChange={(value) => setValues({ ...values, [name]: value })}
        />
      ))}
      {save.error && <Banner tone="danger">{save.error.message}</Banner>}
      <Button type="submit" variant="primary" disabled={!isValid} loading={save.isPending}>
        Save
      </Button>
    </form>
  )
}
