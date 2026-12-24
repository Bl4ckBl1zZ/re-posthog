import { queryOptions } from '@tanstack/react-query'

import { projectPath, request } from '@/api/request'

/** As the server names people in comments and in the history. */
export interface Person {
  uuid: string
  name: string
  email: string
  /** Counts up with each new picture. Null without one. */
  picture?: number | null
}

export interface Reaction {
  emoji: string
  users: Person[]
}

export interface Comment {
  id: string
  scope: string
  item_id: string
  /** The moment in a recording that it is about. */
  item_time: string | null
  content: string
  /** The first comment of the thread that this one answers. */
  source_comment: string | null
  is_task: boolean
  completed_at: string | null
  completed_by: Person | null
  /** Null if the person has left the organisation. */
  created_by: Person | null
  created_at: string
  /** Above 0 once it was edited. */
  version: number
  mentions: Person[]
  reactions: Reaction[]
}

export interface CommentList {
  /** Oldest first, answers behind the comment that they belong to. */
  results: Comment[]
  /** Threads that are older than these. */
  older: number
}

export interface About {
  scope: string
  itemId: string
}

const path = (teamId: number, rest = '') => projectPath(teamId, `comments/${rest}`)

export const commentsKey = (teamId: number, { scope, itemId }: About) => ['comments', teamId, scope, itemId] as const

export const commentsQuery = (teamId: number, about: About, threads: number) =>
  queryOptions({
    queryKey: [...commentsKey(teamId, about), 'list', threads],
    queryFn: ({ signal }) =>
      request<CommentList>('GET', path(teamId), {
        query: { scope: about.scope, item_id: about.itemId, limit: threads },
        signal,
      }),
  })

/** For a number at the button that opens the discussion. Tasks that are done do not count. */
export const commentCountQuery = (teamId: number, about: About) =>
  queryOptions({
    queryKey: [...commentsKey(teamId, about), 'count'],
    queryFn: ({ signal }) =>
      request<{ count: number }>('GET', path(teamId, 'count/'), {
        query: { scope: about.scope, item_id: about.itemId },
        signal,
      }),
  })

export interface CommentedItem {
  item_id: string
  /** With answers. */
  count: number
  last_comment_at: string
}

/** Which things of a kind have comments, the one with the newest first. At most 1,000. `search` looks in their texts. */
export const commentedItemsQuery = (teamId: number, scope: string, search = '', limit = 1000) =>
  queryOptions({
    queryKey: ['comments', teamId, scope, 'items', search, limit],
    queryFn: ({ signal }) =>
      request<{ results: CommentedItem[]; has_more: boolean }>('GET', path(teamId, 'items/'), {
        query: { scope, limit, ...(search !== '' && { search }) },
        signal,
      }),
  })

export interface NewComment {
  scope: string
  item_id: string
  /** ISO 8601. The moment in a recording that it is about. */
  item_time?: string
  content: string
  /** The uuids of the people who get a mail. */
  mentions: string[]
  source_comment?: string
  is_task?: boolean
}

export const createComment = (teamId: number, body: NewComment) => request<Comment>('POST', path(teamId), { body })

export const updateComment = (
  teamId: number,
  id: string,
  body: { content?: string; mentions?: string[]; deleted?: boolean },
) => request<Comment>('PATCH', path(teamId, `${id}/`), { body })

export const setCompleted = (teamId: number, id: string, done: boolean) =>
  request<Comment>('POST', path(teamId, `${id}/${done ? 'complete' : 'reopen'}/`))

export const react = (teamId: number, id: string, emoji: string, on: boolean) =>
  request<Comment>('POST', path(teamId, `${id}/reactions/`), { body: { emoji, on } })

// --- History -------------------------------------------------------------------------

export interface Activity {
  id: number
  /** Null for the server itself, and for people who have left. */
  user: Person | null
  is_system?: boolean
  organization_id: string
  team_id: number | null
  scope: string
  item_id: string
  activity: string
  detail: Record<string, unknown>
  created_at: string
}

export interface ActivityFilters {
  /** Several are separated by commas, as in `FeatureFlag,Insight`. */
  scope?: string | undefined
  item_id?: string | undefined
  /** Several, separated by commas. */
  item_ids?: string | undefined
  /** Only what the server did by itself, or only what people did. */
  is_system?: boolean | undefined
  user?: string | undefined
  activity?: string | undefined
  /** Name of a field that was changed. */
  field?: string | undefined
  /** In names of things and fields. */
  search?: string | undefined
  /** In PostHog's form, such as `-7d`. In the time zone of `timezone`. */
  date_from?: string | undefined
  date_to?: string | undefined
  timezone?: string | undefined
  /** Ids of environments, separated by commas. Only for the whole organisation. */
  teams?: string | undefined
}

export const ACTIVITY_PAGE = 50

/** The history of one project, which all who can open it may read. It takes the id of the project, not of the environment. */
export const projectActivityPath = (projectId: number) => `/api/projects/${projectId}/activity_log/`
/** Of everything in the organisation. Administrators only. */
export const organizationActivityPath = (organizationId: string) => `/api/organizations/${organizationId}/activity_log/`

export const loadActivity = async (path: string, filters: ActivityFilters, before: number | null, signal: AbortSignal) =>
  (
    await request<{ results: Activity[] }>('GET', path, {
      query: { ...filters, limit: ACTIVITY_PAGE, before },
      signal,
    })
  ).results
