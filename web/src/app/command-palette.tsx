import { Autocomplete } from '@base-ui/react/autocomplete'
import { Dialog } from '@base-ui/react/dialog'
import { useNavigate } from '@tanstack/react-router'
import { FolderOpen, type LucideIcon, Moon, Sun, SunMoon } from 'lucide-react'
import { useState } from 'react'

import { POPUP_GROUP_LABEL, POPUP_ITEM } from '@/components/popup'

import { NAV_FOOTER, NAV_GROUPS } from './nav'
import { useCurrentProject } from './session'
import { setTheme } from './theme'

interface Command {
  value: string
  label: string
  keywords: string
  icon: LucideIcon
  run: () => void
}

interface Group {
  value: string
  items: Command[]
}

/** Every word that was typed must be in the name or the keywords. */
function matches(command: Command, search: string) {
  const text = `${command.label} ${command.keywords}`.toLowerCase()
  return search.toLowerCase().split(/\s+/).every((word) => text.includes(word))
}

/** Goes to any page or project by name. Opens with Ctrl+K or Cmd+K. */
export default function CommandPalette({ onClose }: { onClose: () => void }) {
  const navigate = useNavigate()
  const { organization, team } = useCurrentProject()
  const [search, setSearch] = useState('')

  const features = [...NAV_GROUPS.flatMap((group) => group.features), ...NAV_FOOTER]
  const toCommand = ({ label, to, icon, keywords = '' }: (typeof features)[number]['items'][number]): Command => ({
    value: `${to} ${label}`,
    label,
    keywords,
    icon,
    run: () => void navigate({ to, params: { teamId: team.id } }),
  })
  const projects = organization.teams
    .filter(({ id }) => id !== team.id)
    .map((other): Command => {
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
  const theme = (value: 'system' | 'light' | 'dark', label: string, icon: LucideIcon): Command => ({
    value: `theme ${value}`,
    label,
    keywords: 'theme colour color mode appearance',
    icon,
    run: () => setTheme(value),
  })
  const groups: Group[] = [
    { value: 'Go to', items: features.flatMap((feature) => feature.items.map(toCommand)) },
    { value: 'Do', items: features.flatMap((feature) => (feature.commands ?? []).map(toCommand)) },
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
  const shown = groups
    .map((group) => ({ ...group, items: group.items.filter((command) => matches(command, search.trim())) }))
    .filter((group) => group.items.length > 0)

  return (
    <Dialog.Root open onOpenChange={(open) => !open && onClose()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="fixed inset-0 z-40 bg-black/40" />
        <Dialog.Popup className="fixed top-[12vh] left-1/2 z-40 w-[calc(100vw-2rem)] max-w-lg -translate-x-1/2 overflow-hidden rounded-lg border border-line bg-raised shadow-popup outline-none">
          <Dialog.Title className="sr-only">Search and commands</Dialog.Title>
          <Autocomplete.Root
            open
            inline
            items={shown}
            filter={null}
            value={search}
            onValueChange={setSearch}
            itemToStringValue={(command: Command) => command.label}
            autoHighlight="always"
            keepHighlight
          >
            <Autocomplete.Input
              aria-label="Search pages, projects and commands"
              placeholder="Search pages, projects and commands"
              className="h-11 w-full border-b border-line bg-transparent px-4 text-base outline-none pointer-coarse:text-[1rem]"
            />
            <Autocomplete.Empty>
              <p className="px-4 py-6 text-center text-muted">Nothing matches “{search}”.</p>
            </Autocomplete.Empty>
            <Autocomplete.List className="max-h-[min(24rem,60vh)] scroll-py-1 overflow-y-auto p-1 data-empty:p-0">
              {(group: Group) => (
                <Autocomplete.Group key={group.value} items={group.items}>
                  <Autocomplete.GroupLabel className={POPUP_GROUP_LABEL}>{group.value}</Autocomplete.GroupLabel>
                  <Autocomplete.Collection>
                    {(command: Command) => (
                      <Autocomplete.Item
                        key={command.value}
                        value={command}
                        onClick={() => {
                          onClose()
                          command.run()
                        }}
                        className={POPUP_ITEM}
                      >
                        <command.icon size={15} className="text-muted" aria-hidden />
                        {command.label}
                      </Autocomplete.Item>
                    )}
                  </Autocomplete.Collection>
                </Autocomplete.Group>
              )}
            </Autocomplete.List>
          </Autocomplete.Root>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
