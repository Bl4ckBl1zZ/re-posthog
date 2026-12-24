import { useQueryClient } from '@tanstack/react-query'
import { useNavigate, useRouter } from '@tanstack/react-router'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useMe } from '@/app/session'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { meQuery, type Organization } from '@/features/auth/api'

import { createProject } from './api'
import { isNameTaken, NAME_TAKEN } from './names'

/** Makes a project and opens the first step of setting it up. */
export function useCreateProject(organizationId: string) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const router = useRouter()
  return useMutation({
    mutationFn: ({ name }: { name: string }) => createProject(organizationId, name.trim()),
    onSuccess: async (project) => {
      await queryClient.fetchQuery({ ...meQuery, staleTime: 0 })
      await navigate({ to: '/project/$teamId/onboarding', params: { teamId: project.environments[0]?.id ?? project.id } })
      await router.invalidate()
    },
  })
}

/** The name, with a word while typing if another project has it. That is no reason to stop. */
export function ProjectNameField({ organization }: { organization: Pick<Organization, 'projects'> }) {
  const [name, setName] = useState('')
  return (
    <TextField
      label="Name"
      name="name"
      required
      autoFocus
      maxLength={64}
      autoComplete="off"
      placeholder="My project"
      value={name}
      onValueChange={setName}
      hint={isNameTaken(name, organization.projects) ? <span className="text-warning">{NAME_TAKEN}</span> : undefined}
    />
  )
}

interface NewProjectDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
}

export function NewProjectDialog({ open, onOpenChange }: NewProjectDialogProps) {
  const { organization } = useMe()
  if (!organization) return null
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={`Create a project within ${organization.name}`}
      description="A project has its own events, people and settings. Most apps need one. Data cannot be moved from one project to another later."
    >
      <NewProjectForm organization={organization} onClose={() => onOpenChange(false)} />
    </Dialog>
  )
}

function NewProjectForm({ organization, onClose }: { organization: Organization; onClose: () => void }) {
  const create = useCreateProject(organization.id)
  return (
    <Form<{ name: string }> onSubmit={(values) => create.mutate(values, { onSuccess: onClose })} error={create.error}>
      <ProjectNameField organization={organization} />
      <DialogActions>
        <Button onClick={onClose} disabled={create.isPending}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" loading={create.isPending}>
          Create project
        </Button>
      </DialogActions>
    </Form>
  )
}
