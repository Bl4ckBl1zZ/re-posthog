import { useQuery } from '@tanstack/react-query'

import { useQueryRun } from '@/api/query'
import { useTeamId } from '@/app/session'
import { environmentQuery } from '@/features/settings/api'

export type HealthStatus = 'success' | 'warning' | 'loading'
export type HealthCategory = 'events' | 'configuration' | 'performance'

export interface Check {
  id: string
  category: HealthCategory
  title: string
  text: string
  status: HealthStatus
  /** Numbers are wrong without it, so the tab says so. */
  isUrgent: boolean
  action?: { label: string; href: string }
}

/** What arrived in the last week. */
export interface Arrived {
  views: number
  leaves: number
  scrolls: number
  withoutSession: number
  vitals: number
  /** Views from a page that sends to an address of its own. */
  proxied: number
}

const ARRIVED = `SELECT
  countIf(event = '$pageview'),
  countIf(event = '$pageleave'),
  countIf(event = '$pageleave' AND properties.$prev_pageview_max_scroll_percentage != NULL),
  countIf(event = '$pageview' AND ($session_id = NULL OR $session_id = '')),
  countIf(event = '$web_vitals'),
  countIf(event = '$pageview' AND properties.$lib_custom_api_host != NULL)
FROM events
WHERE event IN ('$pageview', '$pageleave', '$web_vitals') AND timestamp > now() - INTERVAL 7 DAY`

const HEALTH = { query: { kind: 'HogQLQuery', query: ARRIVED, tags: { productKey: 'web_analytics', name: 'health' } } }

interface Rule {
  id: string
  category: HealthCategory
  title: string
  good: string
  bad: string
  isUrgent?: boolean
  passes: (arrived: Arrived, urls: readonly string[]) => boolean
  goodAction?: { label: string; page: string }
  badAction?: { label: string; page: string }
}

const RULES: Rule[] = [
  {
    id: 'pageview',
    category: 'events',
    title: '$pageview',
    good: 'Page views arrive as expected. The tab “Web analytics” has the numbers.',
    bad: 'No page views in the last 7 days. Finish the installation to see numbers here.',
    isUrgent: true,
    passes: ({ views }) => views > 0,
    badAction: { label: 'Complete installation', page: 'settings/install' },
  },
  {
    id: 'pageleave',
    category: 'events',
    title: '$pageleave',
    good: 'Bounce rate and session duration are accurate.',
    bad: 'Without $pageleave events, bounce rate and session duration can be wrong.',
    passes: ({ leaves }) => leaves > 0,
    badAction: { label: 'View installation guide', page: 'settings/install' },
  },
  {
    id: 'scroll',
    category: 'events',
    title: 'Scroll depth',
    good: 'How far people scroll on each page is recorded.',
    bad: 'Nothing says how far people scroll before they leave. The web SDK sends it with $pageleave.',
    passes: ({ scrolls }) => scrolls > 0,
    badAction: { label: 'View installation guide', page: 'settings/install' },
  },
  {
    id: 'session',
    category: 'events',
    title: 'Session IDs',
    good: 'Page views belong to sessions.',
    bad: 'Some page views came without a session ID, so sessions and bounce rate leave them out. Mostly these are events from a server that does not pass the ID on.',
    passes: ({ withoutSession }) => withoutSession === 0,
    badAction: { label: 'View installation guide', page: 'settings/install' },
  },
  {
    id: 'urls',
    category: 'configuration',
    title: 'Authorized URLs',
    good: 'The addresses of your sites are known, so you can choose between them.',
    bad: 'No authorized URLs yet. The choice of a domain is empty until you say which sites send events.',
    passes: (_, urls) => urls.length > 0,
    goodAction: { label: 'Manage domains', page: 'settings/web-analytics' },
    badAction: { label: 'Add domains', page: 'settings/web-analytics' },
  },
  {
    id: 'proxy',
    category: 'configuration',
    title: 'Reverse proxy',
    good: 'Your sites send events to an address of your own.',
    bad: 'Ad blockers can stop events on their way to a well-known address, and then numbers are too low. Send them through a domain of your own.',
    isUrgent: true,
    passes: ({ proxied }) => proxied > 0,
    badAction: { label: 'Set up the address', page: 'settings/install' },
  },
  {
    id: 'vitals',
    category: 'performance',
    title: '$web_vitals',
    good: 'LCP, INP and CLS are measured. See how fast your pages are for real people.',
    bad: 'Core Web Vitals (LCP, INP, CLS) measure how fast pages are for real people. Google uses them for its ranking.',
    passes: ({ vitals }) => vitals > 0,
    goodAction: { label: 'View web vitals', page: 'web/web-vitals' },
    badAction: { label: 'Enable web vitals', page: 'settings/autocapture' },
  },
]

export function checksOf(teamId: number, arrived: Arrived | undefined, urls: readonly string[] | undefined): Check[] {
  return RULES.map(({ id, category, title, good, bad, isUrgent = false, passes, goodAction, badAction }) => {
    const base = { id, category, title, isUrgent }
    if (!arrived || !urls) return { ...base, text: '', status: 'loading' }
    const isGood = passes(arrived, urls)
    const action = isGood ? goodAction : badAction
    return {
      ...base,
      text: isGood ? good : bad,
      status: isGood ? 'success' : 'warning',
      ...(action && { action: { label: action.label, href: `/project/${teamId}/${action.page}` } }),
    }
  })
}

export function useHealth() {
  const teamId = useTeamId()
  const run = useQueryRun<number[][]>(teamId, HEALTH)
  const settings = useQuery(environmentQuery(teamId))
  const row = run.data?.results[0]
  const [views = 0, leaves = 0, scrolls = 0, withoutSession = 0, vitals = 0, proxied = 0] = row ?? []
  const arrived = row && { views, leaves, scrolls, withoutSession, vitals, proxied }
  const checks = checksOf(teamId, arrived, settings.data && (settings.data.app_urls ?? []))
  return {
    checks,
    error: run.error ?? settings.error,
    isRunning: run.isRunning,
    refresh: () => {
      run.refresh()
      void settings.refetch()
    },
    hasUrgent: checks.some(({ isUrgent, status }) => isUrgent && status === 'warning'),
  }
}
