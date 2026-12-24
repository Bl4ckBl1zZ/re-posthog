import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi } from '@tanstack/react-router'
import { ChevronDown, CircleHelp, Copy, Flag, Pencil, Plus, Trash2, Video } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useQueryRun } from '@/api/query'
import { request } from '@/api/request'
import { FolderOf } from '@/app/folders'
import { useCurrentProject, useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { AppLink } from '@/components/app-link'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { CodeBlock } from '@/components/code-block'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { Field, TextArea, TextField } from '@/components/field'
import { Menu, MenuItem } from '@/components/menu'
import { Panel } from '@/components/page'
import type { PropertyFilter } from '@/components/property-filter'
import { useFlagChoices } from '@/components/property-filter/api'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { DataTable } from '@/components/table'
import { Tabs } from '@/components/tabs'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { usePersons } from '@/features/persons/api'
import { PersonName } from '@/features/persons/person-card'
import { RecordingsFor } from '@/features/replay/recordings-list'
import { formatNumber } from '@/lib/format'
import { useSettled } from '@/lib/use-settled'

import {
  copyFlag,
  createEarly,
  deleteEarly,
  type EarlyAccessFeature,
  type EarlyAccessInput,
  earlyKey,
  earlyPath,
  restoreEarly,
  type Stage,
  updateEarly,
} from './api'
import { AskDialog } from './ask-dialog'
import { AssigneeSelect } from './assignee'
import { useOtherProjects } from './bulk'
import { NEXT_STAGES, ReleaseDialog, STAGE_LABELS, StageTag, useEarlyRefresh } from './early-parts'
import { JsonField } from './json-field'
import { isJson } from './model'

const newRoute = getRouteApi('/signed-in/project/$teamId/early_access_features/new')
const route = getRouteApi('/signed-in/project/$teamId/early_access_features/$featureId')

function Back() {
  return (
    <BackLink to="/project/$teamId/early_access_features" memoryKey="early-access">
      Early access features
    </BackLink>
  )
}

interface Form {
  name: string
  description: string
  documentation: string
  image: string
  payload: string
  stage: Stage
}
const toForm = (feature?: EarlyAccessFeature): Form => ({
  name: feature?.name ?? '',
  description: feature?.description ?? '',
  documentation: feature?.documentation_url ?? '',
  image: feature?.image_url ?? '',
  payload: feature && Object.keys(feature.payload).length > 0 ? JSON.stringify(feature.payload, null, 2) : '',
  stage: feature?.stage ?? 'draft',
})
const isObject = (text: string) => isJson(text) && /^\s*\{/.test(text)

function findProblem(form: Form): string | undefined {
  if (form.name.trim() === '') return 'Enter a name'
  for (const url of [form.documentation, form.image]) if (url !== '' && !/^https?:\/\//.test(url)) return 'An address must begin with https://'
  if (form.payload.trim() !== '' && !isObject(form.payload)) return 'The payload must be a JSON object'
  return undefined
}
const toInput = (form: Form): EarlyAccessInput => ({
  name: form.name.trim(),
  description: form.description,
  documentation_url: form.documentation,
  image_url: form.image,
  payload: form.payload.trim() === '' ? {} : (JSON.parse(form.payload) as Record<string, unknown>),
})

export function NewFeaturePage() {
  const teamId = useTeamId()
  const navigate = newRoute.useNavigate()
  const refresh = useEarlyRefresh()
  const [form, setForm] = useState(() => toForm())
  const [flag, setFlag] = useState<string | null>(null)
  const [search, setSearch] = useState('')
  const flags = useFlagChoices(teamId, useSettled(search.trim()))
  const create = useMutation({
    mutationFn: () => createEarly(teamId, { ...toInput(form), stage: 'draft', ...(flag !== null && { feature_flag_id: Number(flag) }) }),
    onSuccess: async (feature) => {
      await refresh()
      toast.success('Early access feature saved')
      void navigate({
        to: '/project/$teamId/early_access_features/$featureId',
        params: { teamId, featureId: feature.id },
        search: {},
        ignoreBlocker: true,
      })
    },
  })
  const isDirty = JSON.stringify(form) !== JSON.stringify(toForm()) || flag !== null
  return (
    <>
      <SceneHeader
        name={form.name || 'New early access feature'}
        back={<Back />}
        actions={
          <>
            <LinkButton to="/project/$teamId/early_access_features" params={{ teamId }}>
              Cancel
            </LinkButton>
            <Button variant="primary" loading={create.isPending} disabledReason={findProblem(form)} onClick={() => create.mutate()}>
              Save as draft
            </Button>
          </>
        }
      />
      <UnsavedGuard when={isDirty && !create.isSuccess} />
      <div className="flex max-w-3xl flex-col gap-5">
        {create.error && <Banner tone="danger">{create.error.message}</Banner>}
        <Fields form={form} onChange={setForm}>
          <Field label="Link feature flag (optional)" hint="A feature flag will be generated from the feature name if not provided">
            <Combobox
              aria-label="Link feature flag (optional)"
              placeholder="Select flag"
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
                Do not link this flag
              </Button>
            </div>
          )}
        </Fields>
      </div>
    </>
  )
}

/** What people edit. `children` stand below the name and the description. */
function Fields({ form, onChange, children }: { form: Form; onChange: (form: Form) => void; children?: ReactNode }) {
  const edit = (next: Partial<Form>) => onChange({ ...form, ...next })
  const wrongUrl = (url: string) => (url !== '' && !/^https?:\/\//.test(url) ? 'Begin with https://' : undefined)
  return (
    <>
      <TextField label="Name" required maxLength={200} autoComplete="off" value={form.name} onValueChange={(name) => edit({ name })} />
      <Field label="Description">
        <TextArea rows={3} placeholder="Description (optional)" value={form.description} onChange={(event) => edit({ description: event.target.value })} />
      </Field>
      {children}
      <TextField
        label="Documentation URL (optional)"
        type="url"
        autoComplete="off"
        autoCapitalize="off"
        spellCheck={false}
        placeholder="https://"
        value={form.documentation}
        onValueChange={(documentation) => edit({ documentation })}
        error={wrongUrl(form.documentation)}
      />
      <TextField
        label="Image (optional)"
        type="url"
        autoComplete="off"
        autoCapitalize="off"
        spellCheck={false}
        placeholder="https://"
        hint="Shown on the feature's card in the opt-in UI. A screenshot or short GIF of the feature works well."
        value={form.image}
        onValueChange={(image) => edit({ image })}
        error={wrongUrl(form.image)}
      />
      <JsonField
        label="Payload (optional)"
        placeholder={'{"key": "value", "anotherKey": {"nested": "object"}}'}
        value={form.payload}
        onChange={(payload) => edit({ payload })}
        error={form.payload.trim() !== '' && isJson(form.payload) && !isObject(form.payload) ? 'The payload must be an object: {…}' : undefined}
        hint={
          <>
            Delivered with the list of features when users browse what they can join. It is <strong>separate from the feature flag payload</strong>,
            which comes with the flag. Use it for release notes, or for how your opt-in interface shows the feature.
          </>
        }
      />
    </>
  )
}

export function FeaturePage() {
  const teamId = useTeamId()
  const { featureId } = route.useParams()
  const feature = useQuery({
    queryKey: [...earlyKey(teamId), 'one', featureId],
    queryFn: ({ signal }) => request<EarlyAccessFeature>('GET', earlyPath(teamId, `${featureId}/`), { signal }),
  })
  if (feature.error && !feature.data) return <ErrorState isPage error={feature.error} onRetry={() => void feature.refetch()} />
  if (!feature.data) return <LoadingState />
  return <Page key={feature.data.id} feature={feature.data} />
}

const ABOUT_STAGE: Partial<Record<Stage, ReactNode>> = {
  concept: (
    <Banner>
      The Concept stage is for gathering interest. Users can opt in, but the feature flag will not be enabled until you promote this feature to
      Alpha or later. This lets you gauge demand before releasing any functionality.
    </Banner>
  ),
  alpha: <Banner>Opted-in users have the feature flag enabled for early testing.</Banner>,
  beta: <Banner>Opted-in users have the feature flag enabled for wider testing.</Banner>,
  'general-availability': (
    <Banner tone="success">
      This feature has been promoted to general availability and can no longer be edited. Opted-in users retain access via the feature flag.
    </Banner>
  ),
  archived: <Banner tone="warning">This feature is archived. Nobody gets it by opting in.</Banner>,
}

const isGiven = (stage: Stage) => stage === 'alpha' || stage === 'beta' || stage === 'general-availability'

/** What another stage does to those who opted in. */
function StageWarning({ from, to }: { from: Stage; to: Stage }) {
  if (from === to) return null
  const text =
    to === 'general-availability'
      ? 'The feature becomes read-only, and this cannot be undone. Opted-in users keep access.'
      : isGiven(from) && !isGiven(to)
        ? 'Opted-in users lose the feature: the flag is not enabled for them in this stage.'
        : !isGiven(from) && isGiven(to)
          ? 'The feature flag will be enabled for everybody who has opted in.'
          : null
  return text && <Banner tone="warning">{text}</Banner>
}

function Page({ feature }: { feature: EarlyAccessFeature }) {
  const { team } = useCurrentProject()
  const teamId = team.id
  const { edit: isEditing = false, users = 'in' } = route.useSearch()
  const navigate = route.useNavigate()
  const queryClient = useQueryClient()
  const refresh = useEarlyRefresh()
  const [form, setForm] = useState(() => toForm(feature))
  const [releasing, setReleasing] = useState<EarlyAccessInput | null>(null)
  const [dialog, setDialog] = useState<'delete' | 'copy' | 'how' | null>(null)
  useRecent('early_access_feature', feature.id, feature.name)
  const isFinal = feature.stage === 'general-availability'
  const edits = isEditing && !isFinal
  const setEditing = (on: boolean) => {
    if (on) setForm(toForm(feature))
    void navigate({ search: (before) => ({ ...before, edit: on || undefined }) })
  }
  const save = useMutation({
    mutationFn: (change: EarlyAccessInput) => updateEarly(teamId, feature.id, change),
    onSuccess: async (next) => {
      queryClient.setQueryData([...earlyKey(teamId), 'one', feature.id], next)
      setReleasing(null)
      void navigate({ search: (before) => ({ ...before, edit: undefined }) })
      toast.success('Early access feature saved')
      await refresh()
    },
  })
  const remove = useMutation({
    mutationFn: () => deleteEarly(teamId, feature.id),
    onSuccess: async () => {
      toast.undo('Early access feature deleted', async () => {
        await restoreEarly(teamId, feature.id)
        await refresh()
      })
      void navigate({ to: '/project/$teamId/early_access_features', params: { teamId }, search: {}, ignoreBlocker: true })
      await refresh()
    },
  })
  /** Asks first when the change is the last one that is possible. */
  const change = (next: EarlyAccessInput) => {
    save.reset()
    if (next.stage === 'general-availability') setReleasing(next)
    else save.mutate(next)
  }
  const submit = () => {
    const input = toInput(form)
    change({ ...input, ...(form.stage !== feature.stage && { stage: form.stage }) })
  }
  const flag = feature.feature_flag
  const stages = [
    ...(feature.stage === 'draft' ? [{ value: 'draft' as const, label: 'Draft (default)', disabled: true }] : []),
    ...(feature.stage === 'archived' ? [{ value: 'archived' as const, label: 'Archived', disabled: true }] : []),
    ...NEXT_STAGES.map(({ value }) => ({ value, label: STAGE_LABELS[value] })),
  ]
  const url = `/project/${teamId}/early_access_features/${feature.id}`
  return (
    <>
      <SceneHeader
        name={feature.name}
        description={feature.description}
        canEdit={!isFinal}
        onRename={(name) => save.mutateAsync({ name })}
        onDescribe={(description) => save.mutateAsync({ description })}
        back={<Back />}
        actions={
          edits ? (
            <>
              <Button disabled={save.isPending} onClick={() => setEditing(false)}>
                Cancel
              </Button>
              <Button variant="primary" loading={save.isPending} disabledReason={findProblem(form)} onClick={submit}>
                Save
              </Button>
            </>
          ) : (
            <>
              <StarButton type="early_access_feature" ref={feature.id} name={feature.name} href={url} />
              {!isFinal && (
                <Button icon={<Pencil size={14} aria-hidden />} onClick={() => setEditing(true)}>
                  Edit
                </Button>
              )}
              {feature.stage === 'draft' && (
                <Menu
                  align="end"
                  trigger={
                    <Button variant="primary" loading={save.isPending}>
                      Release <ChevronDown size={14} aria-hidden />
                    </Button>
                  }
                >
                  {NEXT_STAGES.map(({ value, about }) => (
                    <MenuItem key={value} onSelect={() => change({ stage: value })}>
                      <span className="flex flex-col">
                        <span>
                          {STAGE_LABELS[value]}
                          {value === 'beta' && ' (default)'}
                        </span>
                        <span className="text-xs text-muted">{about}</span>
                      </span>
                    </MenuItem>
                  ))}
                </Menu>
              )}
            </>
          )
        }
      />
      <ScenePanel>
        <ScenePanelSection title="Stage">
          <Select<Stage>
            aria-label="Stage"
            options={stages}
            value={feature.stage}
            disabled={isFinal || save.isPending}
            onChange={(stage) => stage !== feature.stage && change({ stage })}
          />
        </ScenePanelSection>
        <ScenePanelSection title="Assignee">
          <AssigneeSelect
            value={feature.assignee?.id ?? null}
            disabled={save.isPending}
            onChange={(id) => save.mutate({ assignee: id === null ? null : { type: 'user', id } })}
          />
        </ScenePanelSection>
        <ScenePanelSection title="Folder">
          <FolderOf type="early_access_feature" ref={feature.id} name={feature.name} href={url} />
        </ScenePanelSection>
        <ScenePanelSection>
          <ScenePanelAction icon={<Copy size={14} aria-hidden />} label="Copy to another project" onClick={() => setDialog('copy')} />
        </ScenePanelSection>
        <ScenePanelSection>
          <ScenePanelAction danger icon={<Trash2 size={14} aria-hidden />} label="Delete" onClick={() => setDialog('delete')} />
        </ScenePanelSection>
      </ScenePanel>
      <UnsavedGuard when={edits && JSON.stringify(form) !== JSON.stringify(toForm(feature)) && !save.isSuccess} />
      <div className="flex flex-col gap-5">
        {save.error && releasing === null && <Banner tone="danger">{save.error.message}</Banner>}
        {!edits && ABOUT_STAGE[feature.stage]}
        <div className="flex max-w-3xl flex-col gap-5">
          <Row label="Connected Feature flag">
            {flag ? (
              <LinkButton
                icon={<Flag size={14} aria-hidden />}
                to="/project/$teamId/feature_flags/$flagId"
                params={{ teamId, flagId: String(flag.id) }}
                search={{}}
              >
                {flag.key}
              </LinkButton>
            ) : (
              <span className="text-muted">No feature flag</span>
            )}
            {flag && !flag.active && <span className="ml-2 text-muted">Disabled, so nobody gets the feature.</span>}
          </Row>
          {feature.stage !== 'draft' && (
            <Row label="Stage">
              {edits ? (
                <div className="flex flex-col gap-2">
                  <div className="max-w-72">
                    <Select<Stage> aria-label="Stage of the feature" options={stages} value={form.stage} onChange={(stage) => setForm({ ...form, stage })} />
                  </div>
                  <StageWarning from={feature.stage} to={form.stage} />
                </div>
              ) : (
                <StageTag stage={feature.stage} />
              )}
            </Row>
          )}
          {edits ? (
            <Fields form={form} onChange={setForm} />
          ) : (
            <>
              <Row label="Documentation URL">
                {feature.documentation_url ? (
                  <a className="text-accent underline wrap-anywhere" href={feature.documentation_url} target="_blank" rel="noreferrer">
                    {feature.documentation_url}
                  </a>
                ) : (
                  <span className="text-muted">No documentation URL</span>
                )}
              </Row>
              <Row label="Image">
                {feature.image_url ? (
                  <Picture key={feature.image_url} url={feature.image_url} />
                ) : (
                  <span className="text-muted">No image</span>
                )}
              </Row>
              <Row label="Payload">
                {Object.keys(feature.payload).length > 0 ? (
                  <CodeBlock label="Payload" code={JSON.stringify(feature.payload, null, 2)} />
                ) : (
                  <span className="text-muted">
                    No payload configured. Payloads let you attach metadata (like release notes) that is delivered to users with the list of features.
                  </span>
                )}
              </Row>
            </>
          )}
        </div>
        <Panel
          title="Notifications"
          description="Get notified when people opt in or out of your feature."
          actions={
            <AppLink href={`/project/${teamId}/destinations/new`} className="inline-flex h-8 items-center gap-1.5 rounded-md border border-control px-3 font-medium hover:bg-sunken">
              <Plus size={14} aria-hidden /> New notification
            </AppLink>
          }
        >
          <p className="text-muted">
            Make a destination for the event <code>$feature_enrollment_update</code>, with the filter <code>$feature_flag</code> = <code>{flag?.key}</code>.
            The property <code>$feature_enrollment</code> says whether somebody joined or left.
          </p>
        </Panel>
        {!edits && flag && (
          <Panel
            title="Users"
            description="When a user opts in or out of the feature they will be listed here."
            actions={
              <Button icon={<CircleHelp size={14} aria-hidden />} onClick={() => setDialog('how')}>
                Implement public opt-in
              </Button>
            }
          >
            <Users
              flagKey={flag.key}
              tab={users}
              onTab={(next) => void navigate({ search: (before) => ({ ...before, users: next === 'in' ? undefined : next }), replace: true })}
            />
          </Panel>
        )}
      </div>
      {releasing && (
        <ReleaseDialog
          feature={feature}
          pending={save.isPending}
          error={save.error}
          onClose={() => setReleasing(null)}
          onRelease={(toAll) => save.mutate({ ...releasing, ...(toAll && { rollout_to_all: true }) })}
        />
      )}
      <ConfirmDialog
        open={dialog === 'delete'}
        onOpenChange={(open) => setDialog(open ? 'delete' : null)}
        title="Permanently delete feature?"
        confirmLabel="Delete"
        pending={remove.isPending}
        error={remove.error}
        onConfirm={() => remove.mutate()}
      >
        Doing so will remove any opt in conditions from the feature flag. The flag itself stays.
      </ConfirmDialog>
      {dialog === 'copy' && <CopyDialog feature={feature} onClose={() => setDialog(null)} />}
      {dialog === 'how' && flag && <HowDialog flagKey={flag.key} onClose={() => setDialog(null)} />}
    </>
  )
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-1">
      <h2 className="font-medium">{label}</h2>
      <div>{children}</div>
    </section>
  )
}

function Picture({ url }: { url: string }) {
  const [isBroken, setBroken] = useState(false)
  if (isBroken) return <span className="text-muted">The image at this address does not load.</span>
  return (
    <img
      src={url}
      alt="As people see it on the card of the feature"
      referrerPolicy="no-referrer"
      className="max-h-48 max-w-full rounded-md border border-line"
      onError={() => setBroken(true)}
    />
  )
}

/** SDKs send a boolean, and other apps the word. */
const CHOICE = `replaceAll(JSONExtractRaw(properties, {property}), '"', '')`

/** Who opted in, or out. Their choice is a property of the person. */
function Users({ flagKey, tab, onTab }: { flagKey: string; tab: 'in' | 'out'; onTab: (tab: 'in' | 'out') => void }) {
  const teamId = useTeamId()
  const property = `$feature_enrollment/${flagKey}`
  const query = {
    kind: 'HogQLQuery',
    query: `SELECT countIf(${CHOICE} = 'true'), countIf(${CHOICE} = 'false') FROM persons`,
    values: { property },
  }
  // The lists below ask for the persons of this moment, and the numbers must fit them.
  const counts = useQueryRun<[joined: number, left: number][]>(teamId, { query }, { isFresh: true })
  const [joined, left] = counts.data?.results[0] ?? []
  const labelOf = (text: string, count: number | undefined) => (count === undefined ? text : `${text} (${formatNumber(count)})`)
  return (
    <Tabs<'in' | 'out'>
      label="Users of this feature"
      value={tab}
      onChange={onTab}
      tabs={[
        { value: 'in', label: labelOf('Opted-In Users', joined), content: <People key="in" property={property} value="true" flagKey={flagKey} /> },
        { value: 'out', label: labelOf('Opted-Out Users', left), content: <People key="out" property={property} value="false" flagKey={flagKey} /> },
      ]}
    />
  )
}

function People({ property, value, flagKey }: { property: string; value: 'true' | 'false'; flagKey: string }) {
  const teamId = useTeamId()
  const [showsRecordings, setShowsRecordings] = useState(false)
  const filters: PropertyFilter[] = [{ type: 'person', key: property, operator: 'exact', value: [value] }]
  const people = usePersons(teamId, '', filters)
  return (
    <div className="flex flex-col gap-3 pt-3">
      {value === 'true' && (
        <div className="flex justify-end">
          <Button icon={<Video size={14} aria-hidden />} aria-expanded={showsRecordings} onClick={() => setShowsRecordings(!showsRecordings)}>
            {showsRecordings ? 'Hide recordings' : 'View recordings'}
          </Button>
        </div>
      )}
      {showsRecordings && <RecordingsFor filter={{ flag: flagKey }} />}
      <DataTable
        label={value === 'true' ? 'Opted-in users' : 'Opted-out users'}
        rows={people.rows}
        rowKey={({ uuid }) => uuid}
        error={people.error}
        onRetry={people.refetch}
        more={people.more}
        empty={<p className="px-4 py-6 text-muted">{value === 'true' ? 'Nobody has opted in yet.' : 'Nobody has opted out.'}</p>}
        columns={[
          {
            id: 'person',
            header: 'Person',
            cell: ({ uuid, distinct_ids: ids, properties }) => <PersonName person={{ id: uuid, distinctId: ids[0] ?? uuid, properties }} />,
          },
          { id: 'id', header: 'ID', belowOnPhone: true, cell: ({ distinct_ids: ids }) => <code className="text-xs wrap-anywhere">{ids[0]}</code> },
          { id: 'created', header: 'Created', belowOnPhone: true, cell: (person) => <TimeAgo value={person.created_at} /> },
        ]}
      />
    </div>
  )
}

function HowDialog({ flagKey, onClose }: { flagKey: string; onClose: () => void }) {
  const quoted = JSON.stringify(flagKey)
  const part = (title: string, code: string) => (
    <section className="flex flex-col gap-1">
      <h3 className="font-semibold">{title}</h3>
      <CodeBlock label={title} code={code} />
    </section>
  )
  return (
    <Dialog open size="lg" onOpenChange={(open) => !open && onClose()} title="How to implement opt-in feature flags">
      <div className="flex flex-col gap-4">
        <p>Implement manual release condition toggles to give your users the ability choose which features they want to try.</p>
        {part('Opt user in', `posthog.updateEarlyAccessFeatureEnrollment(${quoted}, true)`)}
        {part('Opt user out', `posthog.updateEarlyAccessFeatureEnrollment(${quoted}, false)`)}
        {part(
          'Retrieve Previews',
          "posthog.getEarlyAccessFeatures((previewItemData) => {\n  // name, description, stage, flagKey, documentationUrl, imageUrl, payload\n}, true, ['concept', 'alpha', 'beta'])",
        )}
      </div>
    </Dialog>
  )
}

/** Brings the flag there first, and then the feature with it. */
function CopyDialog({ feature, onClose }: { feature: EarlyAccessFeature; onClose: () => void }) {
  const teamId = useTeamId()
  const queryClient = useQueryClient()
  const { others, nameOf } = useOtherProjects()
  const [target, setTarget] = useState<string | null>(null)
  const copy = useMutation({
    mutationFn: async (to: number) => {
      const { feature_flag: flag, name, description, documentation_url, image_url, payload } = feature
      let flagId: number | undefined
      if (flag) {
        const { success, failed } = await copyFlag(teamId, flag.id, { target_project_ids: [to], disable_copied_flag: false, copy_schedule: false })
        if (failed[0]) throw new Error(failed[0].error_message)
        flagId = success[0]?.id
      }
      // As a draft: nobody there has seen it yet.
      return createEarly(to, { name, description, documentation_url, image_url, payload, stage: 'draft', ...(flagId !== undefined && { feature_flag_id: flagId }) })
    },
    onSuccess: async (_, to) => {
      toast.success(`Copied to ${nameOf(to)} as a draft`)
      onClose()
      await queryClient.invalidateQueries({ queryKey: earlyKey(to) })
    },
  })
  return (
    <AskDialog
      open
      onClose={onClose}
      title="Copy to another project"
      error={copy.error}
      actions={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={copy.isPending}
            disabledReason={target === null ? 'Select a project' : undefined}
            onClick={() => target !== null && copy.mutate(Number(target))}
          >
            Copy
          </Button>
        </>
      }
    >
      {others.length === 0 ? (
        <p>Your organization has no other project that you can see.</p>
      ) : (
        <>
          <Field label="Destination project">
            <Combobox aria-label="Destination project" placeholder="Select a project" options={others} value={target} onChange={setTarget} />
          </Field>
          <p className="text-muted">The feature flag is copied too. A flag with the same key there gets the settings of this one. The copy of the feature starts as a draft.</p>
        </>
      )}
    </AskDialog>
  )
}
