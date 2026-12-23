import { useQueryClient } from '@tanstack/react-query'
import { useNavigate, useRouter } from '@tanstack/react-router'

import { useMutation } from '@/api/mutation'
import { Button } from '@/components/button'
import { Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { createOrganization, meQuery } from '@/features/auth/api'
import { createEnvironment } from '@/features/settings/api'

import { useCurrentProject } from './session'

interface NewPlaceProps {
  open: boolean
  onOpenChange: (open: boolean) => void
}

/** To the page with the token of the new environment. */
function useOpenNew() {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const router = useRouter()
  return async (teamId: number) => {
    await queryClient.fetchQuery({ ...meQuery, staleTime: 0 })
    await navigate({ to: '/project/$teamId/settings/install', params: { teamId } })
    await router.invalidate()
  }
}

export function NewOrganizationDialog({ open, onOpenChange }: NewPlaceProps) {
  const openNew = useOpenNew()
  const create = useMutation({
    mutationFn: createOrganization,
    onSuccess: async ({ teams }) => {
      if (teams[0]) await openNew(teams[0].id)
      onOpenChange(false)
    },
  })
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title="New organisation"
      description="It has its own people, projects and data. You are its owner, and nobody else can see it until you invite them."
    >
      <Form<{ name: string; project_name: string }> onSubmit={create.mutate} error={create.error}>
        <TextField label="Name of the organisation" name="name" required autoFocus maxLength={64} autoComplete="off" />
        <TextField label="First project" name="project_name" required maxLength={64} autoComplete="off" />
        <DialogActions>
          <Button onClick={() => onOpenChange(false)}>Cancel</Button>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Create organisation
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}

export function NewEnvironmentDialog({ open, onOpenChange }: NewPlaceProps) {
  const { project } = useCurrentProject()
  const openNew = useOpenNew()
  const create = useMutation({
    mutationFn: ({ name }: { name: string }) => createEnvironment(project.id, name),
    onSuccess: async ({ id }) => {
      await openNew(id)
      onOpenChange(false)
    },
  })
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title="New environment"
      description={`Has its own token, events, people, flags and settings, such as for tests. Dashboards and insights are those of ${project.name}.`}
    >
      <Form<{ name: string }> onSubmit={create.mutate} error={create.error}>
        <TextField label="Name" name="name" required autoFocus maxLength={64} placeholder="Staging" autoComplete="off" />
        <DialogActions>
          <Button onClick={() => onOpenChange(false)}>Cancel</Button>
          <Button type="submit" variant="primary" loading={create.isPending}>
            Create environment
          </Button>
        </DialogActions>
      </Form>
    </Dialog>
  )
}
