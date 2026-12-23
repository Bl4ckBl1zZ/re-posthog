export type Access = 'none' | 'read' | 'write'

/** What a key can be limited to, in PostHog's names. `write` includes `read`. */
export const SCOPE_OBJECTS: { object: string; label: string; note?: string }[] = [
  { object: 'action', label: 'Actions' },
  { object: 'annotation', label: 'Annotations' },
  { object: 'cohort', label: 'Cohorts' },
  { object: 'dashboard', label: 'Dashboards' },
  { object: 'error_tracking', label: 'Error tracking' },
  { object: 'event_definition', label: 'Event definitions' },
  { object: 'feature_flag', label: 'Feature flags' },
  { object: 'group', label: 'Groups' },
  { object: 'insight', label: 'Insights' },
  { object: 'llm_prompt', label: 'AI prompts' },
  { object: 'organization', label: 'Organisation', note: 'Not whether everyone needs a second factor' },
  { object: 'organization_member', label: 'Members', note: 'Not invites, and no new members in a project' },
  { object: 'person', label: 'Persons' },
  { object: 'project', label: 'Project settings', note: 'Not who can see the project' },
  { object: 'property_definition', label: 'Property definitions' },
  { object: 'query', label: 'Queries' },
  { object: 'session_recording', label: 'Session recordings' },
  { object: 'user', label: 'Your account' },
]

export function toScopes(access: Record<string, Access>): string[] {
  return Object.entries(access)
    .filter(([, level]) => level !== 'none')
    .map(([object, level]) => `${object}:${level}`)
}

const labels = new Map(SCOPE_OBJECTS.map(({ object, label }) => [object, label]))

/** `Insights (read), Queries (read)`. */
export function describeScopes(scopes: string[]): string {
  if (scopes.includes('*')) return 'Full access'
  if (scopes.length === 0) return 'No access'
  return scopes
    .map((scope) => {
      const [object = '', level = ''] = scope.split(':')
      return `${labels.get(object) ?? object} (${level})`
    })
    .join(', ')
}
