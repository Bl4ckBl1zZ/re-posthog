import { useQueryClient } from '@tanstack/react-query'
import { Link } from '@tanstack/react-router'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { NewEnvironmentDialog } from '@/app/new-place'
import { useCurrentProject } from '@/app/session'
import { Badge } from '@/components/badge'
import { Button, IconButton } from '@/components/button'
import { ConfirmDialog, Dialog, DialogActions } from '@/components/dialog'
import { TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { toast } from '@/components/toast'
import { meQuery, type TeamSummary } from '@/features/auth/api'

import { deleteEnvironment, environmentQuery, updateEnvironment } from './api'

export function EnvironmentsPanel({ disabled }: { disabled: boolean }) {
  const { organization, project, team, isAdmin } = useCurrentProject()
  const queryClient = useQueryClient()
  const [isCreating, setCreating] = useState(false)
  const [renaming, setRenaming] = useState<TeamSummary | null>(null)
  const [deleting, setDeleting] = useState<TeamSummary | null>(null)
  const teams = organization.teams.filter(({ project_id }) => project_id === project.id)
  // The dashboards and insights of all belong to it.
  const first = teams.find(({ id }) => id === project.id) ?? teams.toSorted((a, b) => a.id - b.id)[0]
  const refresh = () => queryClient.invalidateQueries({ queryKey: meQuery.queryKey })
  const rename = useMutation({
    mutationFn: ({ id, name }: { id: number; name: string }) => updateEnvironment(id, { name }),
    onSuccess: async (next) => {
      queryClient.setQueryData(environmentQuery(next.id).queryKey, next)
      await refresh()
      setRenaming(null)
      toast.success('Environment renamed')
    },
  })
  const remove = useMutation({
    mutationFn: ({ id }: TeamSummary) => deleteEnvironment(id),
    onSuccess: async (_, { id }) => {
      // Nothing on screen may point to it any more.
      if (id === team.id) return window.location.assign('/')
      await refresh()
      setDeleting(null)
      toast.success('Environment deleted')
    },
  })
  return (
    <Panel
      title="Environments"
      description="Each has its own token, events, people and flags. Dashboards and insights are shared."
      actions={
        !disabled && (
          <Button icon={<Plus size={14} aria-hidden />} onClick={() => setCreating(true)}>
            New environment
          </Button>
        )
      }
    >
      <ul aria-label="Environments" className="flex max-w-lg flex-col divide-y divide-line">
        {teams.map((item) => (
          <li key={item.id} className="flex min-h-10 items-center gap-2 py-1">
            <span className="flex min-w-0 flex-1 items-center gap-2">
              <Link
                to="/project/$teamId/settings/project"
                params={{ teamId: item.id }}
                className="truncate font-medium text-accent hover:underline"
              >
                {item.name}
              </Link>
              {item.id === team.id && <Badge>Open now</Badge>}
            </span>
            {!disabled && (
              <IconButton
                size="sm"
                label={`Rename ${item.name}`}
                icon={<Pencil size={14} aria-hidden />}
                onClick={() => {
                  rename.reset()
                  setRenaming(item)
                }}
              />
            )}
            {isAdmin && item.id !== first?.id && (
              <IconButton
                size="sm"
                label={`Delete ${item.name}`}
                icon={<Trash2 size={14} aria-hidden />}
                onClick={() => {
                  remove.reset()
                  setDeleting(item)
                }}
              />
            )}
          </li>
        ))}
      </ul>
      <NewEnvironmentDialog open={isCreating} onOpenChange={setCreating} />
      <Dialog open={renaming !== null} onOpenChange={() => setRenaming(null)} title="Rename environment">
        <Form<{ name: string }>
          onSubmit={({ name }) => renaming && rename.mutate({ id: renaming.id, name })}
          error={rename.error}
        >
          <TextField
            label="Name"
            name="name"
            required
            maxLength={64}
            defaultValue={renaming?.name ?? ''}
            autoComplete="off"
          />
          <DialogActions>
            <Button onClick={() => setRenaming(null)}>Cancel</Button>
            <Button type="submit" variant="primary" loading={rename.isPending}>
              Rename
            </Button>
          </DialogActions>
        </Form>
      </Dialog>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={() => setDeleting(null)}
        title={`Delete ${deleting?.name ?? 'environment'}?`}
        confirmLabel="Delete environment"
        typeToConfirm={deleting?.name ?? ''}
        onConfirm={() => deleting && remove.mutate(deleting)}
        pending={remove.isPending}
        error={remove.error}
      >
        Its events, people, recordings and flags are gone at once, and events sent to it are lost. The data is deleted after
        24 hours. Until then an administrator of the installation can bring it back.
      </ConfirmDialog>
    </Panel>
  )
}
