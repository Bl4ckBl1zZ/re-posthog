import { useRouterState } from '@tanstack/react-router'
import { useEffect } from 'react'

export interface Setting {
  title: string
  /** Its page below the project. */
  page: string
  keywords: string
}

const of = (page: string, settings: [title: string, keywords: string][]) =>
  settings.map(([title, keywords]): Setting => ({ title, page: `settings/${page}`, keywords }))

/**
 * Every setting by the words that stand at it, for the palette. The address of one ends with its title, and the page
 * scrolls to the text that says the same, so a setting that was renamed has to be renamed here too.
 */
export const SETTINGS: Setting[] = [
  ...of('project', [
    ['Time zone', 'date time timezone'],
    ['Weeks start on', 'monday sunday week calendar'],
    ['Web addresses of your app', 'url urls authorized domains toolbar'],
    ['Do not store IP addresses', 'ip privacy anonymize gdpr'],
    ['Count visitors without cookies', 'cookieless privacy gdpr consent'],
    ['Environments', 'staging development new'],
    ['Delete project', 'remove danger'],
  ]),
  ...of('filters', [
    ['Internal and test users', 'filter out colleagues team'],
    ['Path cleaning', 'url regex ids'],
    ['Events that are not stored', 'drop ignore ingestion'],
  ]),
  ...of('persons', [
    ['Properties for the name', 'person display name'],
    ['Use the current properties of persons', 'query time person'],
    ['Do not store persons', 'anonymous processing profiles'],
  ]),
  ...of('autocapture', [
    ['Clicks and form changes', 'autocapture'],
    ['Dead clicks', 'autocapture'],
    ['Web vitals', 'performance lcp cls inp'],
    ['Network timing', 'performance requests recordings'],
    ['Errors', 'exceptions autocapture'],
  ]),
  ...of('retention', [
    ['Keep recordings for, in days', 'replay retention delete'],
    ['Refuse events older than, in days', 'late old import'],
    ['Delete events after, in days', 'retention old'],
  ]),
  ...of('install', [
    ['Add it to your app', 'snippet sdk javascript'],
    ['Project token', 'api key phc host'],
  ]),
  ...of('organization', [
    ['Everyone needs a second factor', '2fa two factor enforce'],
    ['What members may do', 'permissions roles rights invite'],
    ['Only let in these e-mail domains', 'allowed domain sign up'],
    ['Delete organisation', 'organization remove danger'],
  ]),
  ...of('account', [
    ['Theme', 'dark light colour appearance'],
    ['E-mail address', 'change email'],
    ['Password', 'change'],
    ['Delete account', 'remove danger'],
  ]),
  ...of('security', [
    ['Second factor', '2fa two factor authenticator'],
    ['Active sessions', 'devices sign out everywhere'],
  ]),
  ...of('notifications', [
    ['Errors assigned to you', 'issue mail email notification'],
    ['Failing destinations', 'pipeline threshold mail email notification'],
    ['Weekly digest', 'summary report mail email notification'],
    ['Reminders', 'remind me repeat'],
  ]),
]

/** `Time zone` is `time-zone`. */
export const anchorOf = (title: string) =>
  title
    .toLowerCase()
    .replaceAll(/[^\p{L}\p{N}]+/gu, '-')
    .replaceAll(/^-|-$/g, '')

const MARK = ['rounded-sm', 'outline-2', 'outline-offset-4', 'outline-accent']

/** Scrolls to the setting that the address names, as in `settings/project#time-zone`, and marks it for a moment. */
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
      const found = texts.find((element) => anchorOf(element.textContent) === hash)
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
