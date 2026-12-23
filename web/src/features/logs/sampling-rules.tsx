import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'

import { changeRule, createRule, deleteRule, type NewRule, type SamplingRule, samplingRulesQuery } from './api'

const LEVELS = [
  { value: 'DEBUG', label: 'Debug and trace' },
  { value: 'INFO', label: 'Info' },
  { value: 'WARN', label: 'Warn' },
  { value: 'ERROR', label: 'Error and fatal' },
] as const
const KINDS = [
  { value: 'attribute', label: 'Leave out logs with an attribute' },
  { value: 'text', label: 'Leave out logs with a text' },
  { value: 'level', label: 'Keep a part of one level' },
  { value: 'limit', label: 'Limit the logs per second' },
] as const
type RuleForm = (typeof KINDS)[number]['value']

const describe = ({ rule_type, config, source, scope_service }: SamplingRule) => {
  const things = source === 'spans' ? 'spans' : 'logs'
  const from = scope_service === null ? '' : ` of ${scope_service}`
  if (rule_type === 'rate_limit') {
    const { kb_per_second: size, logs_per_second: count } = config
    const limit = typeof size === 'number' ? `${size} KB` : `${typeof count === 'number' ? count : '?'} ${things}`
    return `At most ${limit} per second${from}`
  }
  if (rule_type === 'path_drop') return `Leaves out matching ${things}${from}`
  const actions = Object.entries((config.actions ?? {}) as Record<string, { type?: string; rate?: number }>)
  const parts = actions
    .filter(([, { type }]) => type === 'drop' || type === 'sample')
    .map(([level, { type, rate = 1 }]) => `${level.toLowerCase()} ${type === 'drop' ? '0' : String(Math.round(rate * 1000) / 10)}%`)
  return `Keeps ${parts.length === 0 ? 'everything' : parts.join(', ')}${from}`
}

/** Rules that leave out logs before they are stored. */
export function SamplingRules() {
  const { team, isProjectAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const logs = useQuery(samplingRulesQuery(team.id, 'logs'))
  const spans = useQuery(samplingRulesQuery(team.id, 'spans'))
  const [adding, setAdding] = useState(false)
  const [leaving, setLeaving] = useState<SamplingRule | null>(null)
  const changed = () => queryClient.invalidateQueries({ queryKey: ['logs', team.id, 'rules'] })
  const toggle = useMutation({
    mutationFn: ({ id, enabled }: { id: string; enabled: boolean }) => changeRule(team.id, id, { enabled }),
    onSuccess: changed,
    onError: (error) => toast.error(error.message),
  })
  const remove = useMutation({
    mutationFn: (id: string) => deleteRule(team.id, id),
    onSuccess: async () => {
      await changed()
      setLeaving(null)
    },
  })
  const error = logs.error ?? spans.error
  const rules = [...(logs.data?.results ?? []), ...(spans.data?.results ?? [])]
  return (
    <Panel
      title="Sampling rules"
      actions={
        isProjectAdmin && (
          <Button icon={<Plus size={14} aria-hidden />} onClick={() => setAdding(true)}>
            New rule
          </Button>
        )
      }
    >
      <p className="mb-3 text-muted">
        What a rule leaves out is not stored and cannot be brought back. The first rule that fits decides. Limits count what is
        left.
      </p>
      {error ? (
        <ErrorState error={error} onRetry={() => void Promise.all([logs.refetch(), spans.refetch()])} />
      ) : !logs.data || !spans.data ? (
        <LoadingState />
      ) : rules.length === 0 ? (
        <p className="text-muted">No rules: everything is stored.</p>
      ) : (
        <ul aria-label="Sampling rules" className="flex flex-col gap-3">
          {rules.map((rule) => (
            <li key={rule.id} className="flex items-center justify-between gap-3">
              <Switch
                label={rule.name}
                hint={describe(rule)}
                checked={rule.enabled}
                disabled={!isProjectAdmin || toggle.isPending}
                onChange={(enabled) => toggle.mutate({ id: rule.id, enabled })}
              />
              {isProjectAdmin && (
                <IconButton
                  label={`Delete ${rule.name}`}
                  icon={<Trash2 size={14} aria-hidden />}
                  onClick={() => setLeaving(rule)}
                />
              )}
            </li>
          ))}
        </ul>
      )}
      {adding && <NewRuleDialog onClose={() => setAdding(false)} onSaved={changed} />}
      <ConfirmDialog
        open={leaving !== null}
        onOpenChange={(open) => !open && setLeaving(null)}
        title={`Delete ${leaving?.name ?? ''}?`}
        confirmLabel="Delete rule"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => leaving && remove.mutate(leaving.id)}
      >
        From then on, everything that it left out is stored.
      </ConfirmDialog>
    </Panel>
  )
}

interface Values {
  name: string
  service?: string
  key?: string
  value?: string
  text?: string
  percent?: string
  limit?: string
}

const one = (filter: Record<string, unknown>) => ({
  filter_group: { type: 'AND', values: [{ type: 'AND', values: [filter] }] },
})

const toRule = (kind: RuleForm, level: string, values: Values): NewRule => {
  const shared = { name: values.name, enabled: true, scope_service: values.service?.trim() || null }
  switch (kind) {
    case 'attribute': {
      const filter = { key: values.key, type: 'log_attribute', operator: 'exact', value: [values.value] }
      return { ...shared, rule_type: 'path_drop', config: one(filter) }
    }
    case 'text': {
      const filter = { key: 'message', type: 'log', operator: 'icontains', value: values.text }
      return { ...shared, rule_type: 'path_drop', config: one(filter) }
    }
    case 'level': {
      const actions = { [level]: { type: 'sample', rate: Number(values.percent) / 100 } }
      return { ...shared, rule_type: 'severity_sampling', config: { actions } }
    }
    case 'limit':
      return { ...shared, rule_type: 'rate_limit', config: { logs_per_second: Number(values.limit) } }
  }
}

function NewRuleDialog({ onClose, onSaved }: { onClose: () => void; onSaved: () => Promise<unknown> }) {
  const { team } = useCurrentProject()
  const [kind, setKind] = useState<RuleForm>('attribute')
  const [level, setLevel] = useState<(typeof LEVELS)[number]['value']>('DEBUG')
  const save = useMutation({
    mutationFn: (values: Values) => createRule(team.id, toRule(kind, level, values)),
    onSuccess: async () => {
      await onSaved()
      onClose()
    },
  })
  return (
    <Dialog open sticky closable={!save.isPending} onOpenChange={(open) => !open && onClose()} title="New sampling rule">
      <Form<Values> onSubmit={save.mutate} error={save.error}>
        <TextField label="Name" name="name" required autoFocus maxLength={255} />
        <Field label="What it does">
          <Select options={KINDS} value={kind} onChange={setKind} />
        </Field>
        {kind === 'attribute' && (
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField label="Attribute" name="key" required placeholder="http.route" />
            <TextField label="Value" name="value" required placeholder="/health" />
          </div>
        )}
        {kind === 'text' && <TextField label="Text in the message" name="text" required />}
        {kind === 'level' && (
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label="Level">
              <Select options={LEVELS} value={level} onChange={setLevel} />
            </Field>
            <TextField label="Keep (%)" name="percent" type="number" min={0} max={100} step="any" required defaultValue="10" />
          </div>
        )}
        {kind === 'limit' && (
          <TextField label="Logs per second" name="limit" type="number" min={1} max={1_000_000} required />
        )}
        <TextField label="Only for the service" name="service" hint="Leave it empty for all." />
        <DialogActions>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Create rule
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
