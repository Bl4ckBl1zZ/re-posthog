import { local } from './local'

/** What the sidebar shows, for each browser. */
export const sidebarTab = local<string>('tab', 'apps')
export const isCollapsed = local<boolean>('collapsed', false)
export const sidebarWidth = local<number>('width', 215)
export const isAllOpen = local<boolean>('all.open', true)
export const isRecentOpen = local<boolean>('recents.open', false)
/** Paths of the open folders. */
export const openFolders = local<string[]>('folders.open', [])

const listeners = new Set<() => void>()
/** Runs when the sidebar has to come into sight, also over the page while it is closed. */
export function onReveal(listener: () => void) {
  listeners.add(listener)
  return () => void listeners.delete(listener)
}

/** Opens the tab "Files" at this folder. */
export function showFolder(path: string) {
  const parts = path.split('/').filter(Boolean)
  const above = parts.map((_, index) => parts.slice(0, index + 1).join('/'))
  openFolders.set([...new Set([...openFolders.get(), ...above])])
  sidebarTab.set('files')
  for (const listener of listeners) listener()
}
