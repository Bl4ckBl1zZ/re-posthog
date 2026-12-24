import { useQuery, useQueryClient } from '@tanstack/react-query'
import { getRouteApi, useNavigate, useParams } from '@tanstack/react-router'
import { ChartLine, CirclePlay, Copy, Folder, MousePointerClick, Pin, PinOff, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { MoveToFolder } from '@/app/folders'
import { useTeamId } from '@/app/session'
import { StarButton, useRecent } from '@/app/star'
import { BackLink } from '@/components/back-link'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { isComplete } from '@/components/property-filter'
import { SceneHeader, ScenePanel, ScenePanelAction, ScenePanelSection } from '@/components/scene'
import { ErrorState, LoadingState } from '@/components/states'
import { TagEditor } from '@/components/tag-editor'
import { TimeAgo } from '@/components/time'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { authorName } from '@/features/definitions/api'
import { ReferencesTable } from '@/features/definitions/references'
import { History } from '@/features/discussion'
import { useShortcut } from '@/lib/shortcuts'
import { useEdits } from '@/lib/use-edits'

import { type Action, actionQuery, actionReferencesQuery, type ActionStep, createAction, updateAction } from './api'
import { Collapse } from './collapse'
import { useDeleteAction } from './delete-action'
import { insightOf, recordingsOf } from './links'
import { MatchingEvents } from './matching-events'
import { hasCohorts, PAGEVIEW } from './steps'
import { StepsEditor } from './steps-editor'
import { usePin } from './use-pin'

interface Values {
  name: string
  description: string
  steps: ActionStep[]
}

const incomplete = (steps: readonly ActionStep[]) => steps.some(({ properties = [] }) => !properties.every(isComplete))

const Back = () => (
  <BackLink to="/project/$teamId/actions" memoryKey="actions">
    Actions
  </BackLink>
)

const newRoute = getRouteApi('/signed-in/project/$teamId/actions/new')

function MatchGroups({ steps, onChange }: { steps: ActionStep[]; onChange: (steps: ActionStep[]) => void }) {
  return (
    <Collapse title="Match groups" description="Your action will be triggered whenever any of your match groups are received.">
      <StepsEditor teamId={useTeamId()} steps={steps} onChange={onChange} />
      {incomplete(steps) && <p className="text-muted">A filter has no value yet.</p>}
      {hasCohorts(steps) && (
        <Banner tone="warning">
          Your action uses a cohort filter, which only works for insights and other queries here. SDKs do not know who is in a cohort.
        </Banner>
      )}
    </Collapse>
  )
}

export function NewActionPage() {
  const teamId = useTeamId()
  const { from } = newRoute.useSearch()
  const source = useQuery({ ...actionQuery(teamId, from ?? 0), enabled: from !== undefined })
  if (from === undefined) return <NewAction key="new" start={{ name: '', description: '', steps: [{ event: PAGEVIEW }] }} tags={[]} />
  if (source.data) {
    const { name, description, steps, tags } = source.data
    return <NewAction key={from} start={{ name: `${name} (copy)`, description, steps }} tags={tags} isCopy />
  }
  if (source.error) return <ErrorState isPage error={source.error} onRetry={() => void source.refetch()} />
  return <LoadingState />
}

function NewAction({ start, tags: startTags, isCopy = false }: { start: Values; tags: string[]; isCopy?: boolean }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { values, isDirty, edit } = useEdits<Values>(start)
  const [tags, setTags] = useState(startTags)
  const create = useMutation({
    mutationFn: (body: Values & { tags: string[] }) => createAction(teamId, body),
    onSuccess: async (action) => {
      await queryClient.invalidateQueries({ queryKey: ['actions', teamId] })
      await queryClient.invalidateQueries({ queryKey: ['choices', teamId] })
      toast.success('Action saved')
      void navigate({
        to: '/project/$teamId/actions/$actionId',
        params: { teamId, actionId: String(action.id) },
        // The form is saved, but its guard does not know yet.
        ignoreBlocker: true,
      })
    },
  })
  const isBroken = incomplete(values.steps)
  const save = () => {
    if (!isBroken && !create.isPending) create.mutate({ ...values, tags })
  }
  useShortcut('mod+alt+s', 'Save', save)
  return (
    <>
      <SceneHeader
        name="New action"
        canEdit={false}
        icon={<MousePointerClick size={20} aria-hidden />}
        back={<Back />}
        actions={
          <>
            <LinkButton size="sm" to="/project/$teamId/actions" params={{ teamId }}>
              Cancel
            </LinkButton>
            <Button size="sm" variant="primary" loading={create.isPending} disabled={isBroken} onClick={save}>
              Save
            </Button>
          </>
        }
      />
      <div className="flex flex-col gap-4">
        <Form error={create.error} onSubmit={save}>
          <div className="flex max-w-xl flex-col gap-4">
            <TextField label="Name" name="name" required autoFocus={!isCopy} maxLength={400} value={values.name} onValueChange={(name) => edit({ name })} />
            <Field label="Description" name="description">
              <TextArea
                rows={2}
                placeholder="Enter description (optional)"
                value={values.description}
                onChange={(event) => edit({ description: event.currentTarget.value })}
              />
            </Field>
            <TagEditor
              tags={tags}
              onChange={(next) => {
                setTags(next)
                return Promise.resolve()
              }}
            />
          </div>
        </Form>
        <MatchGroups steps={values.steps} onChange={(steps) => edit({ steps })} />
        <Collapse title="Matching events" description="Recent events that match this action.">
          <MatchingEvents teamId={teamId} saved={null} steps={values.steps} isComplete={!isBroken} />
        </Collapse>
      </div>
      <UnsavedGuard when={(isDirty || isCopy) && !create.isPending && !create.isSuccess} />
    </>
  )
}

export function ActionPage() {
  const teamId = useTeamId()
  const { actionId = '' } = useParams({ strict: false })
  const action = useQuery(actionQuery(teamId, Number(actionId)))
  if (action.data) return <EditAction key={`${teamId} ${action.data.id}`} action={action.data} />
  if (action.error) return <ErrorState isPage error={action.error} onRetry={() => void action.refetch()} />
  return <LoadingState />
}

function EditAction({ action }: { action: Action }) {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const { id, name, description, steps } = action
  const { values, changed, isDirty, edit, onSaved } = useEdits<Values>({ name, description, steps })
  const [isMoving, setMoving] = useState(false)
  useRecent('action', String(id), name)
  const show = async (next: Action) => {
    queryClient.setQueryData(actionQuery(teamId, id).queryKey, next)
    await queryClient.invalidateQueries({ queryKey: ['actions', teamId] })
    await queryClient.invalidateQueries({ queryKey: ['choices', teamId] })
  }
  const saving = useMutation({
    mutationFn: (body: Partial<Values>) => updateAction(teamId, id, body),
    onSuccess: async (next, sent) => {
      onSaved(sent)
      toast.success('Action saved')
      await show(next)
    },
  })
  const restore = useMutation({
    mutationFn: () => updateAction(teamId, id, { deleted: false }),
    onSuccess: show,
    onError: (error) => toast.error('The action was not restored', error.message),
  })
  const pin = usePin()
  const deletion = useDeleteAction(() => void navigate({ to: '/project/$teamId/actions', params: { teamId }, ignoreBlocker: true }))
  const isBroken = incomplete(values.steps)
  const canSave = isDirty && !isBroken && !saving.isPending
  const save = () => {
    if (canSave) saving.mutate(changed)
  }
  useShortcut('mod+alt+s', 'Save', save, { enabled: canSave })
  const isPinned = action.pinned_at !== null
  return (
    <>
      <SceneHeader
        name={values.name}
        onRename={async (next) => edit({ name: next })}
        description={values.description}
        onDescribe={async (next) => edit({ description: next })}
        canEdit={!action.deleted}
        icon={<MousePointerClick size={20} aria-hidden />}
        back={<Back />}
        actions={
          <>
            <StarButton type="action" ref={String(id)} name={name} href={`/project/${teamId}/actions/${id}`} />
            {!action.deleted && (
              <Button size="sm" variant="primary" loading={saving.isPending} disabled={!canSave} onClick={save}>
                {isDirty ? 'Save' : 'No changes'}
              </Button>
            )}
          </>
        }
      />
      <ScenePanel>
        <ScenePanelSection title="Tags">
          <TagEditor
            tags={action.tags}
            canEdit={!action.deleted}
            onChange={async (tags) => {
              await show(await updateAction(teamId, id, { tags }))
            }}
          />
        </ScenePanelSection>
        <ScenePanelSection title="Details">
          <p className="px-1.5 text-muted">
            Created <TimeAgo value={action.created_at} />
            {action.created_by && ` by ${authorName(action.created_by)}`}
          </p>
          <p className="px-1.5 text-muted">
            Changed <TimeAgo value={action.updated_at} />
          </p>
          <ScenePanelAction icon={<Folder size={16} aria-hidden />} label="Move to a folder" onClick={() => setMoving(true)} />
        </ScenePanelSection>
        <ScenePanelSection>
          <LinkButton
            variant="ghost"
            size="sm"
            icon={<CirclePlay size={16} aria-hidden />}
            to="/project/$teamId/replay"
            params={{ teamId }}
            search={recordingsOf(action)}
          >
            View recordings
          </LinkButton>
          <ScenePanelAction icon={<ChartLine size={16} aria-hidden />} label="Try out in Insights" href={insightOf(teamId, action)} />
          <ScenePanelAction
            icon={isPinned ? <PinOff size={16} aria-hidden /> : <Pin size={16} aria-hidden />}
            label={isPinned ? 'Unpin action' : 'Pin action'}
            onClick={() => pin.mutate(action)}
          />
          <ScenePanelAction
            icon={<Copy size={16} aria-hidden />}
            label="Duplicate"
            onClick={() => void navigate({ to: '/project/$teamId/actions/new', params: { teamId }, search: { from: id } })}
          />
        </ScenePanelSection>
        {!action.deleted && (
          <ScenePanelSection>
            <ScenePanelAction danger icon={<Trash2 size={16} aria-hidden />} label="Delete" onClick={() => deletion.remove(action)} />
          </ScenePanelSection>
        )}
      </ScenePanel>
      <div className="flex flex-col gap-4">
        {action.deleted && (
          <Banner tone="warning">
            <span className="flex flex-wrap items-center gap-3">
              This action is deleted.
              <Button size="sm" loading={restore.isPending} onClick={() => restore.mutate()}>
                Restore
              </Button>
            </span>
          </Banner>
        )}
        {saving.error && <Banner tone="danger">{saving.error.message}</Banner>}
        <MatchGroups steps={values.steps} onChange={(next) => edit({ steps: next })} />
        <References id={id} />
        <Collapse title="Matching events" description="Recent events that match this action.">
          <MatchingEvents teamId={teamId} saved={'steps' in changed || action.deleted ? null : { id, name }} steps={values.steps} isComplete={!isBroken} />
        </Collapse>
        <Collapse title="History" description="Who changed what in this action.">
          <History scope="Action" itemId={String(id)} />
        </Collapse>
      </div>
      <MoveToFolder type="action" ref={String(id)} open={isMoving} onClose={() => setMoving(false)} />
      {deletion.dialog}
      <UnsavedGuard when={isDirty} />
    </>
  )
}

/** What would change together with the action. */
function References({ id }: { id: number }) {
  const teamId = useTeamId()
  const { data, error, refetch } = useQuery(actionReferencesQuery(teamId, id))
  const isDestination = ({ type }: { type: string }) => type === 'destination'
  return (
    <>
      <Collapse title="Connected destinations" description="Actions can be used as filters for destinations such as Slack or Webhook delivery.">
        <ReferencesTable
          label="Connected destinations"
          references={data?.filter(isDestination)}
          error={error}
          onRetry={() => void refetch()}
          empty="No destinations found"
          hideType
        />
        <div>
          <LinkButton size="sm" to="/project/$teamId/destinations/new" params={{ teamId }} search={{ template: undefined }}>
            New destination
          </LinkButton>
        </div>
      </Collapse>
      <Collapse title="Used in analytics" description="Insights, experiments, and cohorts that reference this action.">
        <ReferencesTable
          label="Used in analytics"
          references={data?.filter((one) => !isDestination(one))}
          error={error}
          onRetry={() => void refetch()}
          empty="This action is not used anywhere"
        />
      </Collapse>
    </>
  )
}
