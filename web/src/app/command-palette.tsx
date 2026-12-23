import { Dialog } from '@base-ui/react/dialog'
import { useNavigate } from '@tanstack/react-router'
import { FolderOpen, type LucideIcon, Moon, Sun, SunMoon } from 'lucide-react'

import { useFoundObjects } from '@/features/dashboards/search'
import { SearchList, type SearchGroup, type SearchItem } from '@/components/search-list'

import { NAV_FOOTER, NAV_GROUPS, NAV_TOP, type NavItem } from './nav'
import { useCurrentProject, useMe } from './session'
import { setTheme } from './theme'

/** Goes to any page or project by name. Opens with Ctrl+K or Cmd+K. */
export default function CommandPalette({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate()
  const { organization, team } = useCurrentProject()
  const { found, isSearching, onSearch } = useFoundObjects()

  const features = [...NAV_TOP, ...NAV_GROUPS.flatMap((group) => group.features), ...NAV_FOOTER]
  const { is_staff: isInstanceAdmin = false } = useMe()
  const allowed = (item: NavItem) => !item.instanceAdmin || isInstanceAdmin
  const toCommand = ({ label, to, icon, keywords = '' }: (typeof features)[number]['items'][number]): SearchItem => ({
    value: `${to} ${label}`,
    label,
    keywords,
    icon,
    run: () => void navigate({ to, params: { teamId: team.id } }),
  })
  const projects = organization.teams
    .filter(({ id }) => id !== team.id)
    .map((other): SearchItem => {
      const project = organization.projects.find(({ id }) => id === other.project_id)
      const shared = organization.teams.filter((item) => item.project_id === other.project_id).length > 1
      const name = project?.name ?? other.name
      return {
        value: `project ${other.id}`,
        label: shared ? `${name}, ${other.name}` : name,
        keywords: `project switch ${other.id}`,
        icon: FolderOpen,
        run: () => void navigate({ to: '/project/$teamId', params: { teamId: other.id } }),
      }
    })
  const theme = (value: 'system' | 'light' | 'dark', label: string, icon: LucideIcon): SearchItem => ({
    value: `theme ${value}`,
    label,
    keywords: 'theme colour color mode appearance',
    icon,
    run: () => setTheme(value),
  })
  const groups: SearchGroup[] = [
    ...found,
    { value: 'Go to', items: features.flatMap((feature) => feature.items.filter(allowed).map(toCommand)) },
    { value: 'Do', items: features.flatMap((feature) => (feature.commands ?? []).filter(allowed).map(toCommand)) },
    { value: 'Switch project', items: projects },
    {
      value: 'Theme',
      items: [
        theme('light', 'Light theme', Sun),
        theme('dark', 'Dark theme', Moon),
        theme('system', 'Theme of the system', SunMoon),
      ],
    },
  ]
  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-40 bg-black/40" />
        <Dialog.Popup className="fixed top-[12vh] left-1/2 z-40 w-[calc(100vw-2rem)] max-w-lg -translate-x-1/2 overflow-hidden rounded-lg border border-line bg-raised shadow-popup outline-none">
          <Dialog.Title className="sr-only">Search and commands</Dialog.Title>
          <SearchList label="Search insights, dashboards, pages and more" groups={groups} onRun={onClose} onSearch={onSearch} isSearching={isSearching} />
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
