import { useRouterState } from '@tanstack/react-router'
import { useEffect } from 'react'

import { ALL_SETTINGS } from '@/features/settings/sections'

export interface Setting {
  title: string
  /** The page that it is on, as in the menu of the settings. */
  section: string
  /** Its address below the project, as in `settings/project#date-and-time`. */
  path: string
  keywords: string
}

/** `Weekly digest` is `weekly-digest`. */
export const anchorOf = (title: string) =>
  title
    .toLowerCase()
    .replaceAll(/[^\p{L}\p{N}]+/gu, '-')
    .replaceAll(/^-|-$/g, '')

/** The page of notifications by the words that stand at each switch. One that is renamed there has to be renamed here too. */
const NOTIFICATIONS: [title: string, keywords: string][] = [
  ['Mentions', 'comment discussion mail email notification'],
  ['New members', 'joined invite organisation mail email notification'],
  ['Errors assigned to you', 'issue mail email notification'],
  ['Failing destinations', 'pipeline threshold mail email notification'],
  ['Weekly digest', 'summary report mail email notification'],
  ['Reminders', 'remind me repeat'],
]

/** Every setting, for the palette: those of the menu of the settings, and the single notifications. */
export const SETTINGS: Setting[] = [
  ...ALL_SETTINGS.filter(({ id }) => id !== 'notifications').map(({ id, title, keywords = '', section }) => ({
    title,
    section: section.label,
    path: `${section.to.replace('/project/$teamId/', '')}#${id}`,
    keywords,
  })),
  ...NOTIFICATIONS.map(([title, keywords]) => ({
    title,
    section: 'Notifications',
    path: `settings/notifications#${anchorOf(title)}`,
    keywords,
  })),
]

const MARK = ['rounded-sm', 'outline-2', 'outline-offset-4', 'outline-accent']

/**
 * Scrolls to the setting that the address names, as in `settings/project#date-and-time`, and marks it for a moment. It is
 * known by its id, or by the text that stands at it.
 */
export function useShowSetting() {
  const path = useRouterState({ select: (state) => state.location.pathname })
  const hash = useRouterState({ select: (state) => state.location.hash })
  useEffect(() => {
    if (hash === '' || !path.includes('/settings/')) return
    const content = document.getElementById('content')
    if (!content) return
    let timer: ReturnType<typeof setTimeout>
    let marked: HTMLElement | undefined
    const show = () => {
      const texts = [...content.querySelectorAll<HTMLElement>('h2, h3, legend, label')]
      const named = document.getElementById(hash)
      const found = named && content.contains(named) ? named : texts.find((element) => anchorOf(element.textContent) === hash)
      if (!found) return false
      observer.disconnect()
      clearTimeout(timer)
      found.scrollIntoView({ block: 'center' })
      found.classList.add(...MARK)
      marked = found
      timer = setTimeout(() => found.classList.remove(...MARK), 2500)
      return true
    }
    // The page may still be loading.
    const observer = new MutationObserver(show)
    observer.observe(content, { childList: true, subtree: true })
    timer = setTimeout(() => observer.disconnect(), 8000)
    show()
    return () => {
      observer.disconnect()
      clearTimeout(timer)
      marked?.classList.remove(...MARK)
    }
  }, [path, hash])
}
