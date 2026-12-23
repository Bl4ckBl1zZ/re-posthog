import { useQueryClient } from '@tanstack/react-query'
import { getRouteApi, Link, linkOptions } from '@tanstack/react-router'
import { FlaskRound, Plus, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { usePages } from '@/api/pages'
import { useTeamId } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { Field, Input, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { useFlagChoices } from '@/components/property-filter/api'
import { Select } from '@/components/select'
import { SidePanel } from '@/components/side-panel'
import { EmptyState } from '@/components/states'
import { Checkbox } from '@/components/switch'
import { DataTable } from '@/components/table'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { useSettled } from '@/lib/use-settled'

import {
  createEarly,
  deleteEarly,
  type EarlyAccessFeature,
  type EarlyAccessInput,
  earlyKey,
  earlyPath,
  flagsKey,
  type Stage,
  updateEarly,
} from './api'

const route = getRouteApi('/signed-in/project/$teamId/early_access_features')

const STAGES: { value: Stage; label: string; description: string }[] = [
  { value: 'draft', label: 'Draft', description: 'Nobody sees it yet' },
  { value: 'concept', label: 'Concept', description: 'People can show interest, but do not get it' },
  { value: 'alpha', label: 'Alpha', description: 'People who join get it' },
  { value: 'beta', label: 'Beta', description: 'People who join get it' },
  { value: 'general-availability', label: 'Released', description: 'People who joined keep it' },
  { value: 'archived', label: 'Archived', description: 'Nobody gets it by joining any more' },
]
const labelOf = (stage: Stage) => STAGES.find(({ value }) => value === stage)?.label ?? stage

const SNIPPET = `// What people can join
posthog.getEarlyAccessFeatures((features) => {
  // name, description, flagKey, documentationUrl
}, true, ['concept', 'beta'])

// Join or leave
posthog.updateEarlyAccessFeatureEnrollment('flag-key', true)`

export function EarlyAccessPage() {
  const teamId = useTeamId()
  const search = route.useSearch()
  const navigate = route.useNavigate()
  const [creating, setCreating] = useState(false)
  const [text, setText] = useState(search.search ?? '')
  const settled = useSettled(text.trim())
  useEffect(() => {
    void navigate({ search: (before) => ({ ...before, search: settled === '' ? undefined : settled }), replace: true })
  }, [settled, navigate])
  const query = { search: search.search }
  const features = usePages<EarlyAccessFeature>([...earlyKey(teamId), query], earlyPath(teamId), query)
  const open = features.rows?.find(({ id }) => id === search.feature)
  const close = () => void navigate({ search: (before) => ({ ...before, feature: undefined }) })
  return (
    <>
      <PageHeader
        title="Early access"
        description="Let people try features before everybody has them. They join and leave by themselves."
        actions={
          <Button variant="primary" icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
            New feature
          </Button>
        }
      />
      <div className="flex flex-col gap-5">
        <Panel flush>
          <div className="border-b border-line p-3" role="search">
            <Input type="search" aria-label="Search features" placeholder="Search by name" value={text} onValueChange={setText} />
          </div>
          <DataTable
            label="Early access features"
            rows={features.rows}
            rowKey={({ id }) => id}
            error={features.error}
            onRetry={features.refetch}
            more={features.more}
            selectedKey={search.feature ?? null}
            rowLink={({ id }) =>
              linkOptions({
                to: '/project/$teamId/early_access_features',
                params: { teamId },
                search: { ...search, feature: id },
              })
            }
            empty={
              <EmptyState icon={<FlaskRound size={20} aria-hidden />} title={search.search ? 'No feature fits' : 'No early access features yet'}>
                {!search.search && 'Make one, and show people in your app what they can join.'}
              </EmptyState>
            }
            columns={[
              { id: 'name', header: 'Feature', cell: ({ name }) => <span className="font-medium">{name}</span> },
              {
                id: 'stage',
                header: 'Stage',
                cell: ({ stage }) => (
                  <Badge {...(stage === 'alpha' || stage === 'beta' ? { tone: 'info' as const } : stage === 'general-availability' && { tone: 'success' as const })}>
                    {labelOf(stage)}
                  </Badge>
                ),
              },
              {
                id: 'flag',
                header: 'Flag',
                belowOnPhone: true,
                cell: ({ feature_flag: flag }) => (flag ? <FlagLink teamId={teamId} flag={flag} /> : '–'),
              },
              { id: 'created', header: 'Created', belowOnPhone: true, cell: (feature) => <TimeAgo value={feature.created_at} /> },
            ]}
          />
        </Panel>
        <Panel title="In your app" description="The JavaScript SDK lists the features and remembers who joined.">
          <CodeBlock code={SNIPPET} label="JavaScript code" />
        </Panel>
      </div>
      <SidePanel open={open !== undefined} onClose={close} title={open?.name ?? ''} contentKey={open?.id ?? ''}>
        {open && <FeatureDetails feature={open} onDeleted={close} />}
      </SidePanel>
      {creating && <NewFeature onClose={() => setCreating(false)} />}
    </>
  )
}

function FlagLink({ teamId, flag }: { teamId: number; flag: { id: number; key: string } }) {
  return (
    <Link
      className="font-mono text-xs text-accent underline wrap-anywhere"
      to="/project/$teamId/feature_flags/$flagId"
      params={{ teamId, flagId: String(flag.id) }}
      search={{}}
    >
      {flag.key}
    </Link>
  )
}

/** Features and flags show each other. */
function useRefresh() {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  return () =>
    Promise.all([
      queryClient.invalidateQueries({ queryKey: earlyKey(teamId) }),
      queryClient.invalidateQueries({ queryKey: flagsKey(teamId) }),
    ])
}

type Texts = Required<Pick<EarlyAccessFeature, 'name' | 'description' | 'documentation_url' | 'image_url'>>

function TextFields({ feature }: { feature?: EarlyAccessFeature }) {
  return (
    <>
      <TextField label="Name" name="name" required maxLength={200} autoComplete="off" defaultValue={feature?.name ?? ''} />
      <Field label="Description" name="description" hint="People see it when they decide whether to join.">
        <TextArea rows={3} defaultValue={feature?.description ?? ''} />
      </Field>
      <TextField label="Documentation" name="documentation_url" type="url" placeholder="https://" defaultValue={feature?.documentation_url ?? ''} />
      <TextField label="Picture" name="image_url" type="url" placeholder="https://" defaultValue={feature?.image_url ?? ''} />
    </>
  )
}

function NewFeature({ onClose }: { onClose: () => void }) {
  const teamId = useTeamId()
  const refresh = useRefresh()
  const [stage, setStage] = useState<Stage>('draft')
  const [flag, setFlag] = useState<string | null>(null)
  const [search, setSearch] = useState('')
  const flags = useFlagChoices(teamId, useSettled(search.trim()))
  const create = useMutation({
    mutationFn: (body: EarlyAccessInput) => createEarly(teamId, body),
    onSuccess: async () => {
      await refresh()
      toast.success('Feature created')
      onClose()
    },
  })
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title="New early access feature">
      <Form<Texts>
        error={create.error}
        onSubmit={({ name, description, documentation_url, image_url }) =>
          create.mutate({
            name,
            description,
            documentation_url,
            image_url,
            stage,
            ...(flag !== null && { feature_flag_id: Number(flag) }),
          })
        }
      >
        <TextFields />
        <Field label="Stage">
          <Select options={STAGES} value={stage} onChange={setStage} />
        </Field>
        <Field label="Feature flag" hint="Without one, a new flag is made with a key from the name.">
          <Combobox
            aria-label="Feature flag"
            placeholder="Make a new flag"
            options={(flags.data ?? []).map(({ id, key }) => ({ value: String(id), label: key }))}
            value={flag}
            onChange={setFlag}
            onSearch={setSearch}
            loading={flags.isPending}
          />
        </Field>
        {flag !== null && (
          <div>
            <Button size="sm" variant="ghost" onClick={() => setFlag(null)}>
              Make a new flag instead
            </Button>
          </div>
        )}
        <DialogActions>
          <Button onClick={onClose}>Cancel</Button>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Create feature
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

function FeatureDetails({ feature, onDeleted }: { feature: EarlyAccessFeature; onDeleted: () => void }) {
  const teamId = useTeamId()
  const refresh = useRefresh()
  const [stage, setStage] = useState(feature.stage)
  const [toAll, setToAll] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const isRelease = stage === 'general-availability' && feature.stage !== stage
  const save = useMutation({
    mutationFn: (body: EarlyAccessInput) => updateEarly(teamId, feature.id, body),
    onSuccess: async () => {
      await refresh()
      toast.success('Feature saved')
    },
  })
  const remove = useMutation({
    mutationFn: () => deleteEarly(teamId, feature.id),
    onSuccess: async () => {
      setDeleting(false)
      onDeleted()
      await refresh()
      toast.success('Feature deleted')
    },
  })
  return (
    <div className="flex flex-col gap-4">
      {feature.feature_flag && (
        <p>
          Flag: <FlagLink teamId={teamId} flag={feature.feature_flag} />
          {!feature.feature_flag.active && ' (off, so nobody gets the feature)'}
        </p>
      )}
      <Form<Texts>
        error={save.error}
        onSubmit={({ name, description, documentation_url, image_url }) =>
          save.mutate({
            name,
            description,
            documentation_url,
            image_url,
            ...(stage !== feature.stage && { stage, rollout_to_all: isRelease && toAll }),
          })
        }
      >
        <TextFields feature={feature} />
        <Field label="Stage">
          <Select options={STAGES} value={stage} onChange={setStage} />
        </Field>
        {isRelease && (
          <Checkbox label="Release it to everybody" hint="Replaces the conditions of the flag." checked={toAll} onChange={setToAll} />
        )}
        <DialogActions>
          <Button variant="danger" icon={<Trash2 size={14} aria-hidden />} onClick={() => setDeleting(true)}>
            Delete
          </Button>
          <Button type="submit" variant="primary" loading={save.isPending}>
            Save
          </Button>
        </DialogActions>
      </Form>
      <ConfirmDialog
        open={deleting}
        onOpenChange={setDeleting}
        title={`Delete ${feature.name}?`}
        confirmLabel="Delete feature"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => remove.mutate()}
      >
        People who joined lose the feature, unless a condition of the flag fits them. The flag itself stays.
      </ConfirmDialog>
    </div>
  )
}
