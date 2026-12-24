/** The part of an address below the project: `/project/1/insights/abc?a=1` is `insights/abc?a=1`. */
export function belowProject(href: string): string {
  return href.replace(/^https?:\/\/[^/]+/, '').replace(/^\/project\/\d+(?=\/|\?|#|$)/, '').replace(/^\/+/, '')
}

/** Of something that is kept without its project, such as a star. */
export const inProject = (teamId: number, path: string) => `/project/${teamId}/${belowProject(path)}`

/** Pages whose address has no id in it, so that every project has them. */
const SECTIONS = [
  'activity/explore', 'activity/live', 'ai/mcp', 'ai/playground', 'ai/prompts', 'data-management/events',
  'data-management/ingestion-warnings', 'data-management/properties', 'error_tracking/rules', 'error_tracking/settings',
  'error_tracking/source-maps', 'logs/settings', 'replay/playlists', 'replay/settings', 'web/live', 'web/sessions',
  'web/web-vitals',
]

/**
 * Where the same page is in another project, as in PostHog: settings stay on their page, a list stays, and
 * a single thing leads to its list. Between environments of one project the thing itself stays open.
 */
export function pageInOther(path: string, teamId: number, isSameProject: boolean): string {
  const [page = ''] = belowProject(path).split(/[?#]/)
  const parts = page.split('/').filter(Boolean)
  const [first] = parts
  // The first steps are those of one project. Its start page knows whether another one needs them too.
  if (first === undefined || first === 'onboarding') return `/project/${teamId}`
  const go = (rest: string) => `/project/${teamId}/${rest}`
  if (parts.length === 1 || first === 'settings' || first === 'instance') return go(parts.join('/'))
  // Insights, dashboards, cohorts and actions belong to the project. All others to one environment.
  if (isSameProject && !/^(feature_flags|experiments|surveys|early_access_features|persons?|groups|replay|destinations|batch_exports|error_tracking|logs|traces|ai)$/.test(first)) {
    return go(parts.join('/'))
  }
  for (let length = parts.length; length > 1; length--) {
    const begin = parts.slice(0, length).join('/')
    if (SECTIONS.includes(begin)) return go(begin)
  }
  const lists: Record<string, string> = {
    person: 'persons',
    batch_exports: 'destinations',
    activity: 'activity/explore',
    'data-management': 'data-management/events',
  }
  return go(lists[first] ?? first)
}
