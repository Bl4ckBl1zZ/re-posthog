export type Access = 'none' | 'read' | 'write'

export interface ScopeObject {
  /** PostHog's name. `write` includes `read`. */
  object: string
  label: string
  note?: string
}

export interface ScopeGroup {
  label: string
  objects: ScopeObject[]
}

/** What a key can be limited to, by the areas of the app. The server knows the same ones. */
export const SCOPE_GROUPS: ScopeGroup[] = [
  {
    label: 'Product analytics',
    objects: [
      { object: 'alert', label: 'Alerts' },
      { object: 'annotation', label: 'Annotations' },
      { object: 'dashboard', label: 'Dashboards' },
      { object: 'dashboard_template', label: 'Dashboard templates' },
      { object: 'export', label: 'Exports' },
      { object: 'insight', label: 'Insights' },
      { object: 'insight_variable', label: 'SQL variables' },
      { object: 'notebook', label: 'Notebooks' },
      { object: 'query', label: 'Queries', note: 'Read is enough to run them, also over all events' },
      { object: 'sharing_configuration', label: 'Public links' },
      { object: 'subscription', label: 'Subscriptions' },
    ],
  },
  { label: 'Web analytics', objects: [{ object: 'heatmap', label: 'Heatmaps' }] },
  {
    label: 'Events, people & data model',
    objects: [
      { object: 'action', label: 'Actions' },
      { object: 'cohort', label: 'Cohorts' },
      { object: 'event_definition', label: 'Event definitions' },
      { object: 'group', label: 'Groups' },
      { object: 'person', label: 'Persons' },
      { object: 'property_definition', label: 'Property definitions' },
    ],
  },
  {
    label: 'Session replay',
    objects: [
      { object: 'session_recording', label: 'Session recordings' },
      { object: 'session_recording_playlist', label: 'Collections' },
    ],
  },
  {
    label: 'Feature flags, experiments & surveys',
    objects: [
      { object: 'early_access_feature', label: 'Early access features' },
      { object: 'experiment', label: 'Experiments' },
      { object: 'feature_flag', label: 'Feature flags' },
      { object: 'survey', label: 'Surveys' },
    ],
  },
  {
    label: 'Error tracking, logs & tracing',
    objects: [
      { object: 'error_tracking', label: 'Error tracking', note: 'Write also uploads source maps' },
      { object: 'logs', label: 'Logs' },
      { object: 'tracing', label: 'Traces' },
    ],
  },
  {
    label: 'AI',
    objects: [
      { object: 'llm_analytics', label: 'AI analytics' },
      { object: 'llm_prompt', label: 'AI prompts' },
    ],
  },
  {
    label: 'Data pipelines',
    objects: [
      { object: 'batch_export', label: 'Batch exports' },
      { object: 'hog_function', label: 'Destinations' },
    ],
  },
  { label: 'Setup & data management', objects: [{ object: 'ingestion_warning', label: 'Ingestion warnings' }] },
  {
    label: 'Organisation & account',
    objects: [
      { object: 'activity_log', label: 'Activity logs' },
      { object: 'comment', label: 'Comments' },
      { object: 'organization', label: 'Organisation', note: 'Not whether everyone needs a second factor' },
      { object: 'organization_member', label: 'Members', note: 'Not invites, and no new members in a project' },
      { object: 'project', label: 'Project settings', note: 'Not who can see the project' },
      { object: 'user', label: 'Your account' },
    ],
  },
]

export const SCOPE_OBJECTS = SCOPE_GROUPS.flatMap(({ objects }) => objects)

export interface Preset {
  value: string
  label: string
  scopes: string[]
  /** It makes no sense for a key that is limited to some projects. */
  everywhere?: boolean
}

const all = (access: 'read' | 'write') => SCOPE_OBJECTS.map(({ object }) => `${object}:${access}`)

export const PRESETS: Preset[] = [
  { value: 'local_evaluation', label: 'Local feature flag evaluation', scopes: ['feature_flag:read'] },
  { value: 'source_map_upload', label: 'Source map upload', scopes: ['error_tracking:write'] },
  { value: 'analytics', label: 'Performing analytics queries', scopes: ['query:read'] },
  {
    value: 'project_management',
    label: 'Project & user management',
    scopes: ['organization:read', 'organization_member:write', 'project:write'],
  },
  { value: 'mcp_server', label: 'MCP server', scopes: all('write'), everywhere: true },
  { value: 'read_only_access', label: 'Read-only access', scopes: all('read') },
  { value: 'all_access', label: 'All access', scopes: ['*'] },
]

/** All that a secret key of a project can be for. */
export const SERVER_SCOPES = ['experiment:read', 'feature_flag:read', 'logs:read', 'logs:write', 'person:write']

export const SERVER_PRESETS: Preset[] = [
  { value: 'local_evaluation', label: 'Local feature flag evaluation', scopes: ['feature_flag:read'] },
]

/** Of one object. */
export function accessIn(scopes: readonly string[], object: string): Access {
  if (scopes.includes(`${object}:write`)) return 'write'
  return scopes.includes(`${object}:read`) ? 'read' : 'none'
}

/** The scopes with another access for these objects, in a fixed order. */
export function withAccess(scopes: readonly string[], objects: readonly string[], access: Access): string[] {
  const rest = scopes.filter((scope) => scope !== '*' && !objects.includes(scope.split(':')[0] ?? ''))
  return (access === 'none' ? rest : [...rest, ...objects.map((object) => `${object}:${access}`)]).sort()
}

export const sameScopes = (one: readonly string[], other: readonly string[]) => [...one].sort().join() === [...other].sort().join()

/** Groups with an object that has all the words. */
export function searchScopes(groups: readonly ScopeGroup[], text: string): ScopeGroup[] {
  const words = text.toLowerCase().split(/\s+/).filter(Boolean)
  return groups.flatMap((group) => {
    const objects = group.objects.filter(({ object, label }) => {
      const name = `${group.label} ${label} ${object}`.toLowerCase()
      return words.every((word) => name.includes(word))
    })
    return objects.length > 0 ? [{ ...group, objects }] : []
  })
}
