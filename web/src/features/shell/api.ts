import { queryOptions } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'
import type { Me } from '@/features/auth/api'

export type Frequency = 'once' | 'daily' | 'weekly' | 'monthly'

export interface Reminder {
  id: number
  title: string
  frequency: Frequency
  /** Null for one that was sent and does not repeat. */
  next_at: string | null
  created_at: string
}

/** Those of the caller in this project. Nobody else sees them. */
export const remindersQuery = (teamId: number) =>
  queryOptions({
    queryKey: ['reminders', teamId],
    queryFn: ({ signal }) =>
      request<{ results: Reminder[] }>('GET', projectPath(teamId, 'reminders/'), { signal }).then(({ results }) => results),
  })

export type NewReminder = Pick<Reminder, 'title' | 'frequency'> & { next_at: string }
export const createReminder = (teamId: number, body: NewReminder) =>
  request<Reminder>('POST', projectPath(teamId, 'reminders/'), { body })
export const updateReminder = (teamId: number, id: number, body: Partial<NewReminder>) =>
  request<Reminder>('PATCH', projectPath(teamId, `reminders/${id}/`), { body })
export const deleteReminder = (teamId: number, id: number) => request<void>('DELETE', projectPath(teamId, `reminders/${id}/`))

/** Which mails somebody gets. The names are those that the server reads, in `crates/product/src/notices.rs`. */
export interface Notifications {
  /** Somebody mentions this person in a discussion. */
  mentions: boolean
  issue_assigned: boolean
  /** About no destinations, about those that this person has made, or about all. */
  pipeline_failed: 'none' | 'own' | 'all'
  /** Failures in a row from which a mail is sent. */
  pipeline_failures: number
  weekly_digest: boolean
  weekly_errors: boolean
  weekly_web: boolean
  /** Environments that send nothing. */
  muted_teams: number[]
  /** Organisations that do not tell of new members. */
  member_joined_off: string[]
}

type Stored = Partial<Record<keyof Notifications, unknown>>

/** All that is stored, also what this page does not know. */
export const storedNotifications = (me: Pick<Me, 'settings'>): Stored => (me.settings as { notifications?: Stored } | undefined)?.notifications ?? {}

/** Whoever has chosen nothing only hears of mentions and new members. */
export function readNotifications(me: Pick<Me, 'settings'>): Notifications {
  const stored = storedNotifications(me)
  const failures = Number(stored.pipeline_failures)
  return {
    mentions: stored.mentions !== false,
    issue_assigned: stored.issue_assigned === true,
    pipeline_failed: stored.pipeline_failed === 'own' || stored.pipeline_failed === 'all' ? stored.pipeline_failed : 'none',
    pipeline_failures: Number.isInteger(failures) && failures > 0 ? failures : 5,
    weekly_digest: stored.weekly_digest === true,
    weekly_errors: stored.weekly_errors === true,
    weekly_web: stored.weekly_web === true,
    muted_teams: Array.isArray(stored.muted_teams) ? stored.muted_teams.filter((id) => typeof id === 'number') : [],
    member_joined_off: Array.isArray(stored.member_joined_off) ? stored.member_joined_off.filter((id) => typeof id === 'string') : [],
  }
}
