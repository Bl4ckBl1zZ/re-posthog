import { type LinkProps, linkOptions } from '@tanstack/react-router'

import type { Activity } from './api'

/**
 * What the server calls a thing, what people call it, and what to say for all of them. Names of
 * PostHog, and those that this server writes itself.
 */
const KINDS: Record<string, readonly [one: string, many: string]> = {
  Action: ['action', 'actions'],
  AlertConfiguration: ['alert', 'alerts'],
  Annotation: ['annotation', 'annotations'],
  BatchExport: ['batch export', 'batch exports'],
  Cohort: ['cohort', 'cohorts'],
  Comment: ['comment', 'comments'],
  Dashboard: ['dashboard', 'dashboards'],
  EarlyAccessFeature: ['early access feature', 'early access features'],
  ErrorTrackingIssue: ['issue', 'issues'],
  ErrorTrackingRule: ['error rule', 'error rules'],
  ErrorTrackingSymbolSet: ['source map', 'source maps'],
  EventDefinition: ['event definition', 'event definitions'],
  Experiment: ['experiment', 'experiments'],
  FeatureFlag: ['feature flag', 'feature flags'],
  Group: ['group', 'groups'],
  HogFunction: ['destination', 'destinations'],
  Insight: ['insight', 'insights'],
  Organization: ['organisation', 'organisations'],
  OrganizationInvite: ['invite', 'invites'],
  OrganizationMembership: ['member', 'members'],
  Person: ['person', 'persons'],
  PersonalAPIKey: ['personal API key', 'personal API keys'],
  Project: ['project', 'projects'],
  ProjectSecretAPIKey: ['server key', 'server keys'],
  PropertyDefinition: ['property definition', 'property definitions'],
  Replay: ['recording', 'recordings'],
  SessionRecordingPlaylist: ['playlist', 'playlists'],
  Subscription: ['subscription', 'subscriptions'],
  Survey: ['survey', 'surveys'],
  Team: ['project settings', 'project settings'],
  User: ['account', 'accounts'],
}

/** Those that a filter offers, by name. */
export const KIND_OPTIONS = Object.entries(KINDS)
  .map(([value, [one]]) => ({ value, label: capital(one) }))
  .toSorted((a, b) => a.label.localeCompare(b.label))

export const ACTIVITY_OPTIONS = [
  'archived',
  'commented',
  'created',
  'deleted',
  'launched',
  'password_changed',
  'restored',
  'revoked',
  'rolled',
  'updated',
].map((value) => ({ value, label: capital(words(value)) }))

export function capital(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1)
}

/** `members_can_invite` and `SessionRecording` as people write them. */
export function words(name: string): string {
  return name.replaceAll('_', ' ').replaceAll(/([a-z])([A-Z])/g, '$1 $2').toLowerCase()
}

export const nounOf = (scope: string): string => KINDS[scope]?.[0] ?? words(scope)
export const nounsOf = (scope: string): string => KINDS[scope]?.[1] ?? `${words(scope)}s`

export interface Change {
  field: string
  /** Only with `hasValues`: older entries, and fields that may be secret, have the name alone. */
  before?: unknown
  after?: unknown
  hasValues: boolean
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value)

/**
 * The changes of an entry, in all forms that the server writes: names of fields, or objects with
 * the old and the new value.
 */
export function changesOf(detail: Record<string, unknown>): Change[] {
  const listed = Array.isArray(detail.changes) ? (detail.changes as unknown[]) : []
  const changes = listed.flatMap((change): Change[] => {
    if (typeof change === 'string') return [{ field: change, hasValues: false }]
    if (!isObject(change) || typeof change.field !== 'string') return []
    const hasValues = 'before' in change || 'after' in change
    return [{ field: change.field, hasValues, ...(hasValues && { before: change.before ?? null, after: change.after ?? null }) }]
  })
  const names = ['fields', 'set', 'unset'].flatMap((key) => (Array.isArray(detail[key]) ? (detail[key] as unknown[]) : []))
  for (const name of names) {
    const field = String(name)
    if (!changes.some((change) => change.field === field)) changes.push({ field, hasValues: false })
  }
  return changes
}

const MOST = 60

/** A value in a sentence, or `undefined` if it is too long or not simple. */
export function shortValue(value: unknown): string | undefined {
  if (value === null || value === undefined || value === '') return 'nothing'
  if (typeof value === 'boolean') return value ? 'on' : 'off'
  if (typeof value === 'number') return String(value)
  if (typeof value === 'string') return value.length <= MOST && !value.includes('\n') ? `“${value}”` : undefined
  if (Array.isArray(value)) {
    if (value.length === 0) return 'nothing'
    if (!value.every((item) => typeof item === 'string' || typeof item === 'number')) return undefined
    const text = value.join(', ')
    return text.length <= MOST ? text : undefined
  }
  return undefined
}

/** `time zone from “UTC” to “Europe/Berlin”`, or only the name of the field. */
export function describeChange(change: Change): string {
  const field = words(change.field)
  if (!change.hasValues) return field
  const [before, after] = [shortValue(change.before), shortValue(change.after)]
  return before === undefined || after === undefined ? field : `${field} from ${before} to ${after}`
}

const VERBS: Record<string, string> = {
  updated: 'changed',
  commented: 'commented on',
  password_changed: 'changed the password of',
  rolled: 'renewed',
  signed_in: 'signed in to',
}
export const verbOf = (activity: string): string => VERBS[activity] ?? words(activity)

const nameOf = ({ detail }: Pick<Activity, 'detail'>): string | undefined =>
  typeof detail.name === 'string' && detail.name !== '' ? detail.name : undefined

/** The parts of a sentence such as `Kim changed time zone from “UTC” to “Europe/Berlin” on project settings Web shop`. */
export interface Sentence {
  verb: string
  changes: string[]
  /** `insight`, before the name. */
  kind: string
  name: string | undefined
}

export function toSentence(entry: Pick<Activity, 'scope' | 'activity' | 'detail'>): Sentence {
  return {
    verb: verbOf(entry.activity),
    changes: changesOf(entry.detail).map(describeChange),
    kind: nounOf(entry.scope),
    name: nameOf(entry),
  }
}

/** The same as one text, without the person: for tests, and where nothing can be a link. */
export function describeActivity(entry: Pick<Activity, 'scope' | 'activity' | 'detail'>): string {
  const { verb, changes, kind, name } = toSentence(entry)
  const thing = name === undefined ? kind : `${kind} “${name}”`
  return capital(changes.length === 0 ? `${verb} ${thing}` : `${verb} ${changes.join(', ')} on ${thing}`)
}

/** The page of a thing. Undefined without one, and for what was deleted. */
export function itemLink(
  { scope, item_id: id, team_id, activity }: Pick<Activity, 'scope' | 'item_id' | 'team_id' | 'activity'>,
  /** The environment that is open, for entries of the organisation. */
  openTeam: number,
): Pick<LinkProps, 'to' | 'params' | 'search'> | undefined {
  if (activity === 'deleted' || id === '') return undefined
  const teamId = team_id ?? openTeam
  const isNumber = /^\d{1,15}$/.test(id)
  switch (scope) {
    case 'Insight':
      return linkOptions({ to: '/project/$teamId/insights/$shortId', params: { teamId, shortId: id } })
    case 'Dashboard':
      return isNumber ? linkOptions({ to: '/project/$teamId/dashboard/$dashboardId', params: { teamId, dashboardId: Number(id) } }) : undefined
    case 'FeatureFlag':
      return linkOptions({ to: '/project/$teamId/feature_flags/$flagId', params: { teamId, flagId: id } })
    case 'Experiment':
      return linkOptions({ to: '/project/$teamId/experiments/$experimentId', params: { teamId, experimentId: id } })
    case 'Survey':
      return linkOptions({ to: '/project/$teamId/surveys/$surveyId', params: { teamId, surveyId: id } })
    case 'Cohort':
      return linkOptions({ to: '/project/$teamId/cohorts/$cohortId', params: { teamId, cohortId: id } })
    case 'Action':
      return linkOptions({ to: '/project/$teamId/actions/$actionId', params: { teamId, actionId: id } })
    case 'Person':
      return linkOptions({ to: '/project/$teamId/persons/$personId', params: { teamId, personId: id } })
    case 'ErrorTrackingIssue':
      return linkOptions({ to: '/project/$teamId/error_tracking/$issueId', params: { teamId, issueId: id } })
    case 'HogFunction':
      return linkOptions({ to: '/project/$teamId/destinations/$destinationId', params: { teamId, destinationId: id } })
    case 'BatchExport':
      return linkOptions({ to: '/project/$teamId/batch_exports/$exportId', params: { teamId, exportId: id } })
    case 'SessionRecordingPlaylist':
      return linkOptions({ to: '/project/$teamId/replay/playlists/$playlistId', params: { teamId, playlistId: id } })
    case 'Team':
      return isNumber ? linkOptions({ to: '/project/$teamId/settings/project', params: { teamId: Number(id) } }) : undefined
    case 'Organization':
      return linkOptions({ to: '/project/$teamId/settings/organization', params: { teamId } })
    case 'OrganizationInvite':
    case 'OrganizationMembership':
      return linkOptions({ to: '/project/$teamId/settings/members', params: { teamId } })
    case 'ProjectSecretAPIKey':
      return linkOptions({ to: '/project/$teamId/settings/server-keys', params: { teamId } })
    default:
      return undefined
  }
}
