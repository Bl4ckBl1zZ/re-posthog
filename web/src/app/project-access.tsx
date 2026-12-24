import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Trash2 } from 'lucide-react'
import { useState } from 'react'

import { api, unwrap } from '@/api/client'
import { useMutation } from '@/api/mutation'
import { Badge } from '@/components/badge'
import { IconButton } from '@/components/button'
import { Combobox } from '@/components/combobox'
import { ConfirmDialog, Dialog } from '@/components/dialog'
import { Panel } from '@/components/page'
import { RadioGroup } from '@/components/radio-group'
import { Select } from '@/components/select'
import { ErrorState, Skeleton } from '@/components/states'
import { toast } from '@/components/toast'
import { displayName, LEVELS, meQuery } from '@/features/auth/api'
import { membersQuery, projectMembersQuery } from '@/features/settings/api'

import { useCurrentProject, useMe } from './session'

type Role = 'member' | 'admin'
const ROLES = [
  { value: 'member', label: 'Member', description: 'Uses and changes everything in the project' },
  { value: 'admin', label: 'Administrator', description: 'Also changes its settings and who has access' },
] as const

const memberOf = (project: number, user: string) => ({ path: { project: String(project), user } })

/** Who may open this project: everybody in the organisation, or only those who are chosen. */
function ProjectAccess() {
  const client = useQueryClient()
  const me = useMe()
  const { organization, project, isAdmin, isProjectAdmin } = useCurrentProject()
  const chosen = useQuery(projectMembersQuery(project.id))
  const everybody = useQuery({ ...membersQuery(organization.id), retry: false })
  const [opening, setOpening] = useState(false)
  const [leaving, setLeaving] = useState(false)

  const settle = () => client.invalidateQueries({ queryKey: projectMembersQuery(project.id).queryKey })
  const failed = (error: Error) => toast.error('The access could not be changed', error.message)
  const change = useMutation({
    mutationFn: (is_private: boolean) =>
      unwrap(api.PATCH('/api/projects/{project}/', { params: { path: { project: String(project.id) } }, body: { is_private } })),
    onSuccess: async (_, isPrivate) => {
      await client.invalidateQueries({ queryKey: meQuery.queryKey })
      setOpening(false)
      toast.success(isPrivate ? 'Only chosen people can open this project now' : 'Everybody in the organisation can open this project now')
    },
    onError: failed,
  })
  const put = useMutation({
    mutationFn: ({ user, role }: { user: string; role: Role }) =>
      unwrap(api.PUT('/api/projects/{project}/members/{user}/', { params: memberOf(project.id, user), body: { is_admin: role === 'admin' } })),
    onError: failed,
    onSettled: settle,
  })
  const remove = useMutation({
    mutationFn: (user: string) => unwrap(api.DELETE('/api/projects/{project}/members/{user}/', { params: memberOf(project.id, user) })),
    onSuccess: async (_, user) => {
      setLeaving(false)
      // Whoever has gone out may see the project no more.
      if (user === me.uuid) await client.invalidateQueries({ queryKey: meQuery.queryKey })
    },
    onError: failed,
    onSettled: settle,
  })

  if (chosen.error) return <ErrorState error={chosen.error} onRetry={() => void chosen.refetch()} />
  if (!chosen.data) return <Skeleton className="h-32 w-full" />
  const others = (everybody.data ?? []).filter(({ user, level }) => level < LEVELS.admin && !chosen.data.some((member) => member.user.uuid === user.uuid))
  const administrators = (everybody.data ?? []).filter(({ level }) => level >= LEVELS.admin)
  return (
    <div className="flex flex-col gap-4">
      {isProjectAdmin ? (
        <RadioGroup
          label="Who can open this project"
          name="is_private"
          value={project.is_private ? 'chosen' : 'all'}
          options={[
            { value: 'all', label: `Everybody in ${organization.name}`, hint: 'Also those who join later.' },
            { value: 'chosen', label: 'Only chosen people', hint: 'And the administrators of the organisation, who always have access.' },
          ]}
          onChange={(next) => {
            if ((next === 'chosen') === project.is_private) return
            if (next === 'chosen') change.mutate(true)
            else setOpening(true)
          }}
        />
      ) : (
        <p>
          {project.is_private
            ? 'Only chosen people and the administrators of the organisation can open this project.'
            : `Everybody in ${organization.name} can open this project.`}
        </p>
      )}

      <section aria-label="Chosen people" className="flex flex-col gap-2">
        <h3 className="font-medium">Chosen people</h3>
        {!project.is_private && <p className="text-xs text-muted">Everybody has access now. An administrator of the project can be chosen here all the same.</p>}
        {chosen.data.length === 0 ? (
          <p className="text-muted">Nobody yet.</p>
        ) : (
          <ul className="divide-y divide-line rounded-md border border-line">
            {chosen.data.map(({ user, is_admin }) => (
              <li key={user.uuid} className="flex min-h-11 items-center gap-2 px-3 py-1.5">
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate">
                    {displayName(user)}
                    {user.uuid === me.uuid && ' (you)'}
                  </span>
                  {user.name && <span className="truncate text-xs text-muted">{user.email}</span>}
                </span>
                {isProjectAdmin ? (
                  <Select
                    inline
                    aria-label={`Role of ${displayName(user)}`}
                    options={ROLES}
                    value={is_admin ? 'admin' : 'member'}
                    onChange={(role) => put.mutate({ user: user.uuid, role })}
                  />
                ) : (
                  is_admin && <Badge>Administrator</Badge>
                )}
                {(isProjectAdmin || user.uuid === me.uuid) && (
                  <IconButton
                    size="sm"
                    label={`Remove ${displayName(user)}`}
                    icon={<Trash2 size={14} aria-hidden />}
                    onClick={() => (user.uuid === me.uuid && !isAdmin ? setLeaving(true) : remove.mutate(user.uuid))}
                  />
                )}
              </li>
            ))}
          </ul>
        )}
        {isProjectAdmin && !everybody.error && (
          <Combobox
            aria-label="Add somebody"
            placeholder={others.length > 0 ? 'Add somebody of the organisation' : 'Nobody is left to add'}
            disabled={others.length === 0}
            value={null}
            options={others.map(({ user }) => ({ value: user.uuid, label: displayName(user), ...(user.name && { description: user.email }) }))}
            onChange={(user) => user && put.mutate({ user, role: 'member' })}
          />
        )}
      </section>
      {project.is_private && administrators.length > 0 && (
        <p className="text-xs text-muted">Always with access: {administrators.map(({ user }) => displayName(user)).join(', ')}.</p>
      )}
      <ConfirmDialog
        open={opening}
        onOpenChange={setOpening}
        title="Open this project to everybody?"
        confirmLabel="Open to everybody"
        pending={change.isPending}
        onConfirm={() => change.mutate(false)}
      >
        Everybody in {organization.name} will see all of its data. The people who were chosen stay on the list.
      </ConfirmDialog>
      <ConfirmDialog
        open={leaving}
        onOpenChange={setLeaving}
        title="Take yourself out?"
        confirmLabel="Take me out"
        pending={remove.isPending}
        onConfirm={() => remove.mutate(me.uuid)}
      >
        {project.is_private ? 'You can no longer open this project.' : 'You lose the role that you have in this project.'}
      </ConfirmDialog>
    </div>
  )
}

/** From the menu at the top left. */
export function ProjectAccessDialog({ onClose }: { onClose: () => void }) {
  const { project } = useCurrentProject()
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={`Who has access to ${project.name}`}>
      <ProjectAccess />
    </Dialog>
  )
}

/** The same on the page with the settings of the project. */
export function ProjectAccessPanel() {
  return (
    <Panel title="Who has access">
      <ProjectAccess />
    </Panel>
  )
}
