import { Activity, BookOpen, Keyboard, Server, Stethoscope } from 'lucide-react'
import type { ReactElement } from 'react'

import { Menu, MenuItems } from '@/components/menu'
import { showKeys } from '@/lib/shortcuts'

import { Version } from './account-menu'
import { inProject } from './place'
import { useMe, useTeamId } from './session'

/** Opens the list of all keys, which has its place in `components/shortcut-help.tsx`. */
const showShortcuts = () => window.dispatchEvent(new KeyboardEvent('keydown', { key: '?', bubbles: true, cancelable: true }))

/** Where to read on, and how this server is doing. */
export function HelpMenu({ trigger }: { trigger: ReactElement }) {
  const teamId = useTeamId()
  const { is_staff: isInstanceAdmin = false } = useMe()
  const at = (path: string) => inProject(teamId, path)
  return (
    <Menu side="top" trigger={trigger}>
      <MenuItems
        items={[
          { label: 'SDK setup and token', icon: <BookOpen size={14} aria-hidden />, href: at('settings/install') },
          {
            label: 'Keyboard shortcuts',
            icon: <Keyboard size={14} aria-hidden />,
            keys: showKeys('?').flat(),
            // After the menu has closed, which would take the focus back.
            onSelect: () => setTimeout(showShortcuts, 200),
          },
          { label: 'Ingestion warnings', icon: <Stethoscope size={14} aria-hidden />, separator: true, href: at('data-management/ingestion-warnings') },
          { label: 'Live events', icon: <Activity size={14} aria-hidden />, href: at('activity/live') },
          isInstanceAdmin && { label: 'Instance', icon: <Server size={14} aria-hidden />, separator: true, href: at('instance') },
        ]}
      />
      <Version />
    </Menu>
  )
}
