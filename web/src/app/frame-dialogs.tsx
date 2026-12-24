import { Dialog } from '@base-ui/react/dialog'
import { Plus } from 'lucide-react'
import { lazy, Suspense, useEffect } from 'react'

import { InviteDialog } from '@/features/settings/invite-dialog'
import { NewProjectDialog } from '@/features/settings/new-project-dialog'

import { CustomizeDialog } from './customize'
import { NewEnvironmentDialog, NewOrganizationDialog } from './new-place'
import { openInFrame, useOpened } from './open'
import { byTag, useOrganizations, usePlaces } from './places'
import { ProjectAccessDialog } from './project-access'
import { type BoxGroup, SearchBoxOf } from './search-box'
import { useCurrentProject, useMe } from './session'

const CommandPalette = lazy(() => import('./command-palette'))
const close = () => openInFrame(null)

/** The dialogs that open from anywhere: by keys, the menu at the top left or the sidebar. */
export function FrameDialogs() {
  const opened = useOpened()
  // Nothing opens by itself when somebody comes back to a project.
  useEffect(() => close, [])
  return (
    <>
      {opened === 'palette' && (
        <Suspense>
          <CommandPalette onClose={close} />
        </Suspense>
      )}
      {opened === 'projects' && <SwitchProject />}
      {opened === 'organisations' && <SwitchOrganization />}
      {opened === 'customize' && <CustomizeDialog onClose={close} />}
      {opened === 'access' && <ProjectAccessDialog onClose={close} />}
      {opened === 'invite' && <InviteDialog onClose={close} />}
      <NewProjectDialog open={opened === 'new-project'} onOpenChange={(open) => !open && close()} />
      <NewEnvironmentDialog open={opened === 'new-environment'} onOpenChange={(open) => !open && close()} />
      <NewOrganizationDialog open={opened === 'new-organisation'} onOpenChange={(open) => !open && close()} />
    </>
  )
}

function Switcher({ title, label, groups }: { title: string; label: string; groups: BoxGroup[] }) {
  return (
    <Dialog.Root open onOpenChange={(open) => !open && close()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-40 bg-black/40" />
        <Dialog.Popup className="fixed top-[12vh] left-1/2 z-40 w-[calc(100vw-2rem)] max-w-md -translate-x-1/2 overflow-hidden rounded-lg border border-line bg-raised shadow-popup outline-none">
          <Dialog.Title className="sr-only">{title}</Dialog.Title>
          <SearchBoxOf label={label} groups={groups} onRun={close} />
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  )
}

function SwitchProject() {
  const { environments, projects } = usePlaces()
  const { canCreateProjects, isProjectAdmin } = useCurrentProject()
  return (
    <Switcher
      title="Change project"
      label="Search projects"
      groups={[
        // The environment first: it is what people change most.
        { value: 'Environment', items: environments.map(({ id, name, href, current }) => ({ value: `environment ${id}`, label: name, href, current })) },
        ...byTag(projects).map(({ tag, places }) => ({
          value: tag === undefined ? 'Project' : `Projects, ${tag}`,
          items: places.map(({ id, name, href, current, tags }) => ({ value: `project ${id}`, label: name, href, current, keywords: [id, ...tags].join(' ') })),
        })),
        {
          value: 'New',
          items: [
            // After this box has closed, or it would close the next one too.
            ...(canCreateProjects ? [{ value: 'new', label: 'New project', icon: Plus, run: () => setTimeout(() => openInFrame('new-project')) }] : []),
            ...(isProjectAdmin
              ? [{ value: 'new environment', label: 'New environment', icon: Plus, run: () => setTimeout(() => openInFrame('new-environment')) }]
              : []),
          ],
        },
      ]}
    />
  )
}

function SwitchOrganization() {
  const me = useMe()
  const { organizations, invites, change, accept } = useOrganizations()
  return (
    <Switcher
      title="Change organisation"
      label="Search organisations"
      groups={[
        { value: 'Organisation', items: organizations.map(({ id, name, current }) => ({ value: id, label: name, current, run: () => change(id) })) },
        { value: 'Invites to you', items: invites.map((invite) => ({ value: invite.id, label: `Join ${invite.organization_name}`, run: () => accept(invite) })) },
        {
          value: 'New',
          items: me.can_create_organizations
            ? [{ value: 'new organisation', label: 'New organisation', icon: Plus, run: () => setTimeout(() => openInFrame('new-organisation')) }]
            : [],
        },
      ]}
    />
  )
}
