import { useQuery } from '@tanstack/react-query'
import { useRouter } from '@tanstack/react-router'
import { useEffect } from 'react'

import { isDialogOpen } from '@/components/dialog'
import { ShortcutHelp } from '@/components/shortcut-help'
import { environmentQuery } from '@/features/settings/api'
import { setProjectCalendar } from '@/lib/date-range'
import { reopen } from '@/lib/list-memory'
import { useShortcut } from '@/lib/shortcuts'

import { openAccountMenu } from './account-menu'
import { useCreateIn } from './create-in'
import { isCollapsed } from './files-state'
import { useHomeChoice } from './home-choice'
import { getOpened, openInFrame } from './open'
import { inProject } from './place'
import { useScenePanel } from './scene-panel'
import { useCurrentProject } from './session'
import { useShowSetting } from './settings-index'
import { setTheme } from './theme'

const EVERYWHERE = { group: 'Everywhere' }
const GO = { group: 'Go to' }

/** Light becomes dark and the other way round. */
function turnTheme() {
  const { theme } = document.documentElement.dataset
  const isDark = theme === undefined ? window.matchMedia('(prefers-color-scheme: dark)').matches : theme === 'dark'
  setTheme(isDark ? 'light' : 'dark')
}

/** The keys that work on every page, and what else runs along with it. Draws only the list of keys. */
export function FrameKeys() {
  const router = useRouter()
  const { team } = useCurrentProject()
  const home = useHomeChoice()
  const panel = useScenePanel()
  const go = (path: string) => () => {
    const href = inProject(team.id, path)
    // A list that is open already keeps its filters.
    reopen(href)
    router.history.push(href)
  }

  useShortcut('mod+k', 'Search and commands', () => openInFrame('palette'), EVERYWHERE)
  useShortcut('mod+b', 'Close or open the sidebar', () => isCollapsed.set(!isCollapsed.get()), EVERYWHERE)
  useShortcut('[', 'Close or open the sidebar', () => isCollapsed.set(!isCollapsed.get()), EVERYWHERE)
  useShortcut(']', 'Close or open the panel of a page', () => panel.toggle(), EVERYWHERE)
  useShortcut('g then p', 'Change project', () => openInFrame('projects'), EVERYWHERE)
  useShortcut('g then o', 'Change organisation', () => openInFrame('organisations'), EVERYWHERE)
  useShortcut('g then a', 'Account and project menu', openAccountMenu, EVERYWHERE)
  useShortcut('g then t', 'Light or dark theme', turnTheme, EVERYWHERE)

  useShortcut('g then h', 'Home', go(home.path), GO)
  useShortcut('g then s', 'Settings', go('settings'), GO)
  useShortcut('s then q then l', 'SQL', go('sql'), GO)

  // Ctrl+K works while somebody types as well, and closes what it has opened.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.key.toLowerCase() !== 'k') return
      if (!(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return
      event.preventDefault()
      // It would leave the page, and what the dialog shows may never be shown again.
      if (isDialogOpen()) return
      openInFrame(getOpened() === 'palette' ? null : 'palette')
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [])

  // Calendars go by the days and weeks of the project.
  const { data } = useQuery(environmentQuery(team.id))
  const timeZone = data?.timezone ?? team.timezone
  const weekStart = data?.week_start_day === 1 ? 1 : 0
  useEffect(() => setProjectCalendar({ timeZone, weekStart }), [timeZone, weekStart])

  useCreateIn()
  useShowSetting()
  return <ShortcutHelp />
}
