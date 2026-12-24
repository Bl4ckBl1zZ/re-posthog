import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useCurrentProject, useMe } from '@/app/session'
import { Button } from '@/components/button'
import { ConfirmDialog } from '@/components/dialog'
import { Field } from '@/components/field'
import { Select } from '@/components/select'
import { LEVELS } from '@/features/auth/api'

import { deleteProject, moveProject } from './api'
import { Setting, SettingsPage } from './setting'

const ONLY = 'Only administrators of the organisation can do this.'

export function DangerZonePage() {
  return (
    <SettingsPage title="Danger zone">
      <Setting id="project-move" description="Takes this project with all its data to another organisation of yours.">
        <MoveProject />
      </Setting>
      <Setting id="project-delete" description="Deletes this project with all its data for good.">
        <DeleteProject />
      </Setting>
    </SettingsPage>
  )
}

function MoveProject() {
  const { project, organization, isAdmin } = useCurrentProject()
  const me = useMe()
  const [target, setTarget] = useState<string>()
  const [open, setOpen] = useState(false)
  const move = useMutation({
    mutationFn: (id: string) => moveProject(project.id, id),
    // Nothing on screen or in memory may know of the old place.
    onSuccess: () => window.location.assign(`/project/${project.environments[0]?.id ?? project.id}/settings/danger-zone`),
  })
  const others = me.organizations.filter(({ id, membership_level }) => id !== organization.id && membership_level >= LEVELS.admin)
  const chosen = others.find(({ id }) => id === target)
  const reason = !isAdmin ? ONLY : others.length === 0 ? 'You manage no other organisation.' : chosen ? undefined : 'Choose an organisation first'
  return (
    <div className="flex max-w-lg flex-col gap-4">
      <p>
        Its members lose access, unless they belong to the other organisation too. Events go on coming in, and the token stays the
        same.
      </p>
      <Field label="Organisation">
        <Select
          options={others.map(({ id, name }) => ({ value: id, label: name }))}
          placeholder="Select an organisation"
          {...(target !== undefined && { value: target })}
          onChange={setTarget}
          disabled={!isAdmin || others.length === 0}
        />
      </Field>
      <div>
        <Button
          variant="danger"
          disabledReason={reason}
          onClick={() => {
            move.reset()
            setOpen(true)
          }}
        >
          Move {project.name}
        </Button>
      </div>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title={`Move ${project.name} to ${chosen?.name ?? ''}?`}
        confirmLabel="Move project"
        typeToConfirm={project.name}
        onConfirm={() => chosen && move.mutate(chosen.id)}
        pending={move.isPending}
        error={move.error}
      >
        Everybody in {chosen?.name} who may open projects sees it from then on, and those in {organization.name} do not any more.
      </ConfirmDialog>
    </div>
  )
}

function DeleteProject() {
  const { project, isAdmin } = useCurrentProject()
  const [open, setOpen] = useState(false)
  const remove = useMutation({
    mutationFn: () => deleteProject(project.id),
    // A fresh start: nothing on screen or in memory may point to the project any more.
    onSuccess: () => window.location.assign('/'),
  })
  return (
    <>
      <p className="mb-3 max-w-xl">Deletes {project.name} with all its events, people, recordings, dashboards and flags.</p>
      <Button variant="danger" disabledReason={isAdmin ? undefined : ONLY} onClick={() => setOpen(true)}>
        Delete project
      </Button>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title={`Delete ${project.name}?`}
        confirmLabel="Delete project"
        typeToConfirm={project.name}
        onConfirm={() => remove.mutate()}
        pending={remove.isPending}
        error={remove.error}
      >
        The project is gone for everyone at once, and events sent to it are lost. Its data is deleted after 24 hours. Until then an
        administrator of the installation can bring it back, and after that nobody can.
      </ConfirmDialog>
    </>
  )
}
