import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog } from '@/components/dialog'
import { Field, TextField } from '@/components/field'
import { Panel } from '@/components/page'
import { RadioGroup } from '@/components/radio-group'
import { SceneHeader } from '@/components/scene'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { Switch } from '@/components/switch'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import { changeRule, createRule, deleteRule, LEVELS, logBarsQuery, logCountQuery, type LogsFilter, ruleQuery, type SamplingRule, servicesQuery } from './api'
import { DROP_LEVELS, NEW_RULE, type RuleDraft, ruleProblem, toRule, toRuleDraft } from './drop-rules'
import { AttributeFilters } from './filters'
import { useTimeZone } from './time-zone'
import { ChartState, VolumeChart } from './volume-chart'

const route = getRouteApi('/signed-in/project/$teamId/logs/drop-rules/$ruleId')
const DAY = { date_from: '-24h', date_to: null }

export function DropRulePage() {
  const { team } = useCurrentProject()
  const { ruleId } = route.useParams()
  const isNew = ruleId === 'new'
  const rule = useQuery({ ...ruleQuery(team.id, ruleId), enabled: !isNew })
  if (isNew) return <RuleForm key="new" rule={null} saved={NEW_RULE} />
  if (rule.error && !rule.data) return <ErrorState isPage error={rule.error} onRetry={() => void rule.refetch()} />
  if (!rule.data) return <LoadingState />
  return <RuleForm key={ruleId} rule={rule.data} saved={toRuleDraft(rule.data)} />
}

const back = (teamId: number) => (
  <Link to="/project/$teamId/logs/settings" params={{ teamId }} hash="drop-rules" className="hover:underline">
    Drop rules
  </Link>
)

function RuleForm({ rule, saved }: { rule: SamplingRule | null; saved: RuleDraft | null }) {
  const { team, isProjectAdmin } = useCurrentProject()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [draft, setDraft] = useState(saved ?? NEW_RULE)
  const [leaving, setLeaving] = useState(false)
  const edit = (next: Partial<RuleDraft>) => setDraft((before) => ({ ...before, ...next }))
  const isDirty = saved !== null && JSON.stringify(draft) !== JSON.stringify(saved)
  const problem = ruleProblem(draft)
  const leave = () => void navigate({ to: '/project/$teamId/logs/settings', params: { teamId: team.id }, hash: 'drop-rules', ignoreBlocker: true })
  const changed = () => queryClient.invalidateQueries({ queryKey: ['logs', team.id, 'rules'] })
  const save = useMutation({
    mutationFn: () => (rule ? changeRule(team.id, rule.id, toRule(draft)) : createRule(team.id, toRule(draft))),
    onSuccess: async () => {
      leave()
      await changed()
      toast.success(rule ? 'Drop rule saved' : 'Drop rule created')
    },
  })
  const remove = useMutation({
    mutationFn: (id: string) => deleteRule(team.id, id),
    onSuccess: async () => {
      leave()
      await changed()
      toast.success('Drop rule deleted')
    },
  })
  const services = useQuery(servicesQuery(team.id, { dateRange: DAY }))
  const isSpans = rule?.source === 'spans'
  const things = isSpans ? 'spans' : 'logs'
  return (
    <>
      <UnsavedGuard when={isDirty && !save.isPending} />
      <SceneHeader
        name={rule?.name ?? 'New drop rule'}
        back={back(team.id)}
        actions={
          rule &&
          isProjectAdmin && (
            <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setLeaving(true)}>
              Delete
            </Button>
          )
        }
      />
      <div className="flex max-w-4xl flex-col gap-4">
        {!isProjectAdmin && <Banner>Only admins of the project can change this.</Banner>}
        {saved === null && rule ? (
          <Panel title="This rule was made with other settings">
            <p className="mb-2">It does more than this form can show, so it can only be turned on or off, moved and deleted.</p>
            <pre className="overflow-x-auto rounded-md bg-sunken p-3 font-mono text-xs">{JSON.stringify(rule.config, null, 2)}</pre>
          </Panel>
        ) : (
          <>
            <Panel>
              <div className="flex flex-col gap-4">
                <TextField label="Name" required maxLength={255} value={draft.name} onValueChange={(name) => edit({ name })} />
                <Switch label="Enabled" checked={draft.enabled} onChange={(enabled) => edit({ enabled })} />
                <RadioGroup
                  label="Action"
                  name="action"
                  value={draft.action}
                  onChange={(action) => edit({ action })}
                  options={[
                    { value: 'drop', label: 'Drop', hint: `Matching ${things} are not stored.` },
                    { value: 'limit', label: 'Rate limit', hint: `Matching ${things} are stored up to a limit, and the rest is not.` },
                    // Spans have no level.
                    ...(isSpans ? [] : [{ value: 'levels' as const, label: 'Sample by level', hint: 'Only a part of each level is stored.' }]),
                  ]}
                />
                {draft.action === 'limit' && (
                  <div className="flex flex-wrap items-end gap-2">
                    <div className="w-40">
                      <TextField label="Limit" type="number" min={1} max={1_000_000} value={draft.limit} onValueChange={(limit) => edit({ limit })} />
                    </div>
                    <Select
                      inline
                      aria-label="Unit"
                      options={[
                        { value: 'logs', label: `${things} per second` },
                        { value: 'kb', label: 'KB per second' },
                      ]}
                      value={draft.unit}
                      onChange={(unit) => edit({ unit })}
                    />
                  </div>
                )}
                {draft.action === 'levels' && (
                  <div className="grid gap-4 sm:grid-cols-4">
                    {DROP_LEVELS.map(({ value, label }) => (
                      <TextField
                        key={value}
                        label={`${label} (%)`}
                        type="number"
                        min={0}
                        max={100}
                        step="any"
                        value={draft.keep[value]}
                        onValueChange={(share) => edit({ keep: { ...draft.keep, [value]: share } })}
                      />
                    ))}
                  </div>
                )}
              </div>
            </Panel>
            <Panel title="Match filters" description={`Which ${things} the rule is for. All of them must fit.`}>
              <div className="flex flex-col gap-4">
                <Field label="Service">
                  <Combobox
                    options={[
                      { value: '', label: 'All services' },
                      ...(services.data?.results ?? []).filter(({ value }) => value !== '').map(({ value }) => ({ value, label: value })),
                    ]}
                    value={draft.service}
                    onChange={(service) => edit({ service })}
                    {...(draft.service !== '' && { valueLabel: draft.service })}
                  />
                </Field>
                {draft.action !== 'levels' && (
                  <AttributeFilters
                    product={isSpans ? 'traces' : 'logs'}
                    dateRange={DAY}
                    filters={draft.filters}
                    onChange={(filters) => edit({ filters })}
                  />
                )}
                {!isSpans && <Preview draft={draft} />}
              </div>
            </Panel>
          </>
        )}
        {save.error && <Banner tone="danger">{save.error.message}</Banner>}
        {isProjectAdmin && saved !== null && (
          <div className="sticky bottom-0 z-10 flex flex-wrap items-center gap-2 border-t border-line bg-page py-3">
            <Button variant="primary" loading={save.isPending} disabled={problem !== null || (rule !== null && !isDirty)} onClick={() => save.mutate()}>
              {rule ? 'Save changes' : 'Create rule'}
            </Button>
            <Button onClick={leave}>Cancel</Button>
            {problem !== null && isDirty && <span className="text-warning">{problem}</span>}
          </div>
        )}
      </div>
      <ConfirmDialog
        open={leaving}
        onOpenChange={setLeaving}
        title={`Delete ${rule?.name ?? ''}?`}
        confirmLabel="Delete rule"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => rule && remove.mutate(rule.id)}
      >
        From then on, everything that it left out is stored.
      </ConfirmDialog>
    </>
  )
}

/** The logs of the last day that fit, so that nobody drops more than they want. */
function Preview({ draft }: { draft: RuleDraft }) {
  const { team } = useCurrentProject()
  const [timeZone] = useTimeZone()
  const wanted = useSettled(
    JSON.stringify({
      ...(draft.service !== '' && { serviceNames: [draft.service] }),
      ...(draft.action !== 'levels' && draft.filters.length > 0 && { filterGroup: draft.filters }),
    }),
    500,
  )
  const filter: LogsFilter = { dateRange: DAY, ...(JSON.parse(wanted) as Partial<LogsFilter>) }
  const bars = useQuery(logBarsQuery(team.id, filter))
  const count = useQuery(logCountQuery(team.id, filter))
  return (
    <section aria-label="Volume preview">
      <h3 className="mb-1 font-semibold">
        Volume preview
        <span className="ml-2 font-normal text-muted">
          {count.data ? `${formatNumber(count.data.count)} stored logs of the last 24 hours match` : 'The last 24 hours'}
        </span>
      </h3>
      <ChartState error={bars.data ? null : bars.error} isLoading={!bars.data} isEmpty={bars.data?.every((bar) => bar.count === 0) ?? false} onRetry={() => void bars.refetch()}>
        <VolumeChart label="Matching logs" bars={bars.data ?? []} by="severity" order={LEVELS} timeZone={timeZone} loading={bars.isPlaceholderData} />
      </ChartState>
    </section>
  )
}
