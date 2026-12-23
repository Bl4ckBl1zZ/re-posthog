import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from '@tanstack/react-router'
import { Pin, PinOff } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { Button } from '@/components/button'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { PageHeader, Panel } from '@/components/page'
import { isComplete } from '@/components/property-filter'
import { ErrorState, LoadingState } from '@/components/states'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'
import { useEdits } from '@/lib/use-edits'

import { type Action, actionQuery, type ActionStep, createAction, updateAction } from './api'
import { MatchingEvents } from './matching-events'
import { StepsEditor } from './steps-editor'

interface Values {
  name: string
  description: string
  steps: ActionStep[]
}

const incomplete = (steps: readonly ActionStep[]) =>
  steps.some(({ properties = [] }) => !properties.every(isComplete))

function Back() {
  const teamId = useTeamId()
  return (
    <Link to="/project/$teamId/actions" params={{ teamId }} className="hover:underline">
      Actions
    </Link>
  )
}

function ActionForm({
  values,
  edit,
  error,
  pending,
  saved,
  label,
  onSubmit,
}: {
  values: Values
  edit: (change: Partial<Values>) => void
  error: Error | null
  pending: boolean
  /** Nothing has changed, so there is nothing to save. */
  saved: boolean
  label: string
  onSubmit: () => void
}) {
  const teamId = useTeamId()
  return (
    <Form onSubmit={onSubmit} error={error}>
      <Panel>
        <div className="flex max-w-xl flex-col gap-4">
          <TextField
            label="Name"
            name="name"
            required
            maxLength={400}
            value={values.name}
            onValueChange={(name) => edit({ name })}
          />
          <Field label="Description" name="description">
            <TextArea
              rows={2}
              value={values.description}
              onChange={(event) => edit({ description: event.currentTarget.value })}
            />
          </Field>
        </div>
      </Panel>
      <Panel title="Events" description="An event belongs to the action if it matches one of these groups completely.">
        <StepsEditor teamId={teamId} steps={values.steps} onChange={(steps) => edit({ steps })} />
      </Panel>
      <MatchingEvents teamId={teamId} steps={values.steps} isComplete={!incomplete(values.steps)} />
      <div className="flex items-center gap-3">
        <Button type="submit" variant="primary" loading={pending} disabled={saved || incomplete(values.steps)}>
          {label}
        </Button>
        {incomplete(values.steps) && <span className="text-muted">A filter has no value yet.</span>}
      </div>
    </Form>
  )
}

export function NewActionPage() {
  const teamId = useTeamId()
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const [values, setValues] = useState<Values>({ name: '', description: '', steps: [{ event: '$pageview' }] })
  const create = useMutation({
    mutationFn: (body: Values) => createAction(teamId, body),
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
  return (
    <>
      <PageHeader title="New action" back={<Back />} />
      <ActionForm
        values={values}
        edit={(change) => setValues((before) => ({ ...before, ...change }))}
        error={create.error}
        pending={create.isPending}
        saved={false}
        label="Create action"
        onSubmit={() => create.mutate(values)}
      />
      <UnsavedGuard when={values.name !== '' && !create.isPending && !create.isSuccess} />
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
  const queryClient = useQueryClient()
  const { name, description, steps } = action
  const { values, changed, isDirty, edit, onSaved } = useEdits<Values>({ name, description, steps })
  const save = useMutation({
    mutationFn: (body: Partial<Values>) => updateAction(teamId, action.id, body),
    onSuccess: async (next, sent) => {
      queryClient.setQueryData(actionQuery(teamId, action.id).queryKey, next)
      onSaved(sent)
      toast.success('Action saved')
      await queryClient.invalidateQueries({ queryKey: ['actions', teamId] })
      await queryClient.invalidateQueries({ queryKey: ['choices', teamId] })
    },
  })
  const isPinned = action.pinned_at !== null
  const pin = useMutation({
    mutationFn: (pinned_at: string | null) => updateAction(teamId, action.id, { pinned_at }),
    onSuccess: async (next) => {
      queryClient.setQueryData(actionQuery(teamId, action.id).queryKey, next)
      await queryClient.invalidateQueries({ queryKey: ['actions', teamId] })
    },
    onError: (error) => toast.error(error.message),
  })
  return (
    <>
      <PageHeader
        title={action.name}
        back={<Back />}
        {...(action.deleted && { description: 'This action is deleted.' })}
        actions={
          <Button
            icon={isPinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />}
            loading={pin.isPending}
            onClick={() => pin.mutate(isPinned ? null : new Date().toISOString())}
          >
            {isPinned ? 'Unpin' : 'Pin'}
          </Button>
        }
      />
      <ActionForm
        values={values}
        edit={edit}
        error={save.error}
        pending={save.isPending}
        saved={!isDirty}
        label="Save changes"
        onSubmit={() => save.mutate(changed)}
      />
      <UnsavedGuard when={isDirty} />
    </>
  )
}
