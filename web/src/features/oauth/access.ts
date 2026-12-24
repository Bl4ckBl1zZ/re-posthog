export type Level = 'none' | 'read' | 'write'

const LABELS: Record<string, string> = {
  action: 'Actions',
  activity_log: 'Activity log',
  alert: 'Alerts',
  annotation: 'Annotations',
  batch_export: 'Batch exports',
  cohort: 'Cohorts',
  comment: 'Comments',
  dashboard: 'Dashboards',
  dashboard_template: 'Dashboard templates',
  early_access_feature: 'Early access features',
  error_tracking: 'Error tracking',
  event_definition: 'Event definitions',
  experiment: 'Experiments',
  export: 'Exports',
  feature_flag: 'Feature flags',
  group: 'Groups',
  heatmap: 'Heatmaps',
  hog_function: 'Destinations',
  ingestion_warning: 'Ingestion warnings',
  insight: 'Insights',
  insight_variable: 'SQL variables',
  llm_analytics: 'AI observability',
  llm_prompt: 'AI prompts',
  logs: 'Logs',
  notebook: 'Notebooks',
  organization: 'Organisation',
  organization_member: 'Members',
  person: 'Persons',
  project: 'Project settings',
  property_definition: 'Property definitions',
  query: 'Queries',
  session_recording: 'Session recordings',
  session_recording_playlist: 'Recording collections',
  sharing_configuration: 'Sharing',
  subscription: 'Subscriptions',
  survey: 'Surveys',
  tracing: 'Traces',
  user: 'Your account',
}

export interface Area {
  object: string
  label: string
  canWrite: boolean
  /** The app sees this in any case. */
  isBasic: boolean
}

const objectOf = (scope: string) => scope.split(':')[0] ?? ''

/** One line for each kind of thing that the app asks for. */
export function areasOf(scopes: string[], basic: string[]): Area[] {
  const objects = [...new Set(scopes.map(objectOf))]
  return objects
    .map((object) => ({
      object,
      label: LABELS[object] ?? object,
      canWrite: scopes.includes(`${object}:write`),
      isBasic: basic.some((scope) => objectOf(scope) === object),
    }))
    .sort((a, b) => a.label.localeCompare(b.label))
}

export type Access = 'read' | 'write' | 'custom'

/** `write` includes `read`. */
export function chosenScopes(areas: Area[], access: Access, levels: Record<string, Level>): string[] {
  return areas.flatMap(({ object, canWrite }) => {
    const level = access === 'custom' ? (levels[object] ?? 'read') : access
    if (level === 'none') return []
    return [`${object}:${level === 'write' && canWrite ? 'write' : 'read'}`]
  })
}

/** `Can change insights, dashboards. Can read all else that it needs.` in a few words. */
export function describeAccess(scopes: string[]): string {
  const names = (level: string) =>
    scopes.filter((scope) => scope.endsWith(`:${level}`)).map((scope) => LABELS[objectOf(scope)] ?? objectOf(scope))
  const [reads, writes] = [names('read'), names('write')]
  const parts = [writes.length > 0 && `Change: ${writes.join(', ')}`, reads.length > 0 && `Read: ${reads.join(', ')}`]
  return parts.filter(Boolean).join('. ')
}
