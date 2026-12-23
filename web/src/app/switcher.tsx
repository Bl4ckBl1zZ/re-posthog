import { useQueryClient } from '@tanstack/react-query'
import { useNavigate, useRouter } from '@tanstack/react-router'
import { ChevronsUpDown, Plus } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { Popover } from '@/components/popover'
import { type SearchGroup, SearchList } from '@/components/search-list'
import { toast } from '@/components/toast'
import { meQuery, setCurrentOrganization } from '@/features/auth/api'

import { NewEnvironmentDialog, NewOrganizationDialog } from './new-place'
import { useCurrentProject, useMe } from './session'

/** Two capital letters, to tell projects apart at a glance. */
function initials(name: string) {
  const words = name.split(/[\s_-]+/).filter(Boolean)
  return ((words[0]?.[0] ?? '?') + (words[1]?.[0] ?? words[0]?.[1] ?? '')).toUpperCase()
}

/** Changes organisation, project and, where a project has several, environment. */
export function ProjectSwitcher() {
  const me = useMe()
  const [open, setOpen] = useState(false)
  const [creating, setCreating] = useState<'environment' | 'organisation' | null>(null)
  const close = () => setCreating(null)
  const { organization, project, team, canCreateProjects, isProjectAdmin } = useCurrentProject()
  const navigate = useNavigate()
  const router = useRouter()
  const queryClient = useQueryClient()

  const changeOrganization = useMutation({
    mutationFn: setCurrentOrganization,
    onSuccess: async (next) => {
      queryClient.setQueryData(meQuery.queryKey, next)
      // The start page knows where to go, also when there is no project yet.
      await navigate({ to: '/' })
      await router.invalidate()
    },
    onError: (error) => toast.error('Could not change the organisation', error.message),
  })

  const teams = organization.teams.filter((item) => item.project_id === project.id)
  const firstTeam = (projectId: number) => organization.teams.find((item) => item.project_id === projectId)
  const go = (teamId: number) => navigate({ to: '/project/$teamId', params: { teamId } })

  const groups: SearchGroup[] = [
    // The environment first: it is what people change most.
    {
      value: 'Environment',
      items: (teams.length > 1 ? teams : []).map(({ id, name }) => ({
        value: `environment ${id}`,
        label: name,
        current: id === team.id,
        run: () => void go(id),
      })),
    },
    {
      value: 'Project',
      items: organization.projects.flatMap(({ id, name }) => {
        const target = firstTeam(id)
        if (!target) return []
        const current = id === project.id
        return [{ value: `project ${id}`, label: name, current, run: () => void go(current ? team.id : target.id) }]
      }),
    },
    {
      value: 'Organisation',
      items: (me.organizations.length > 1 ? me.organizations : []).map(({ id, name }) => ({
        value: `organisation ${id}`,
        label: name,
        current: id === organization.id,
        run: () => {
          if (id !== organization.id) changeOrganization.mutate(id)
        },
      })),
    },
    {
      value: 'New',
      items: [
        ...(canCreateProjects
          ? [{ value: 'new', label: 'New project', icon: Plus, run: () => void navigate({ to: '/new-project' }) }]
          : []),
        ...(isProjectAdmin
          ? [{ value: 'new environment', label: 'New environment', icon: Plus, run: () => setCreating('environment') }]
          : []),
        ...(me.can_create_organizations
          ? [{ value: 'new organisation', label: 'New organisation', icon: Plus, run: () => setCreating('organisation') }]
          : []),
      ],
    },
  ]

  return (
    <>
      <Popover
        label="Change project"
        open={open}
        onOpenChange={setOpen}
        trigger={
          <button
            type="button"
            className="flex h-10 w-full min-w-0 items-center gap-2 rounded-md px-1.5 text-left hover:bg-sunken data-popup-open:bg-sunken"
          >
            <span
              aria-hidden
              className="flex size-7 shrink-0 items-center justify-center rounded-md bg-accent-soft text-xs font-semibold text-accent"
            >
              {initials(project.name)}
            </span>
            <span className="flex min-w-0 flex-1 flex-col leading-tight">
              <span className="truncate font-semibold">{project.name}</span>
              <span className="truncate text-xs text-muted">{teams.length > 1 ? team.name : organization.name}</span>
            </span>
            <span className="sr-only">Change project</span>
            <ChevronsUpDown size={14} className="shrink-0 text-muted" aria-hidden />
          </button>
        }
      >
        <div className="flex w-72 max-w-(--available-width) flex-col">
          <SearchList label="Search projects" groups={groups} onRun={() => setOpen(false)} />
        </div>
      </Popover>
      <NewEnvironmentDialog open={creating === 'environment'} onOpenChange={close} />
      <NewOrganizationDialog open={creating === 'organisation'} onOpenChange={close} />
    </>
  )
}
