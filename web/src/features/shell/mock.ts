import { fail, type MockFeature, page } from '@/testing/mock'
import { mockState } from '@/testing/state'

import type { FolderEntry, OwnInvite, RecentItem, StarredItem, Thing } from '@/app/api'
import { LEVELS } from '@/features/auth/api'

import type { Reminder } from './api'

/** Those that are always there. The browser tests load this file too, so it takes nothing from the app but types. */
const KINDS = ['Actions', 'Cohorts', 'Collections', 'Dashboards', 'Destinations', 'Early access', 'Experiments', 'Feature flags', 'Insights', 'Surveys']

const thing = (type: string, ref: string, name: string, folder: string, more: Partial<FolderEntry> = {}): FolderEntry => ({
  type,
  ref,
  name,
  folder,
  shortcut: null,
  created_by: 1,
  created_at: '2026-12-01T09:00:00Z',
  ...more,
})

interface ShellState {
  starred: StarredItem[]
  recent: RecentItem[]
  folders: string[]
  entries: FolderEntry[]
  invites: OwnInvite[]
  reminders: Reminder[]
  /** By project. */
  members: Map<number, { user: { uuid: string; name: string; email: string }; is_admin: boolean }[]>
  nextId: number
}

export const shell = mockState(
  (): ShellState => ({
    starred: [],
    recent: [],
    folders: ['Growth', 'Growth/Launch', 'Unfiled', ...KINDS.map((name) => `Unfiled/${name}`)],
    entries: [
      thing('dashboard', '1', 'Shop overview', 'Growth'),
      thing('dashboard', '2', 'Marketing', 'Unfiled/Dashboards', { created_by: 2 }),
      thing('insight', 'abc123', 'Sign-ups', 'Growth/Launch'),
      thing('feature_flag', '1', 'new-checkout', 'Unfiled/Feature flags', { created_at: '2026-12-20T09:00:00Z' }),
    ],
    invites: [],
    reminders: [],
    members: new Map(),
    nextId: 1000,
  }),
)

const parentOf = (path: string) => path.split('/').slice(0, -1).join('/')
const isIn = (path: string, folder: string) => path === folder || path.startsWith(`${folder}/`)

export const mock: MockFeature = (world) => {
  const state = shell(world)
  const people = [
    { uuid: world.user.uuid, name: world.user.name, email: world.user.email },
    { uuid: 'u2', name: 'Kim Sample', email: 'kim@example.com' },
    { uuid: 'u3', name: 'Alex Placeholder', email: 'alex@example.com' },
  ]
  const membersOf = (project: string | undefined) => {
    const id = Number(project)
    const members = state.members.get(id) ?? []
    state.members.set(id, members)
    return members
  }
  const same = (a: Thing, b: Thing) => a.type === b.type && a.ref === b.ref
  const file = (item: Thing) => {
    const found = state.entries.find((entry) => entry.shortcut === null && same(entry, item))
    if (!found) throw fail(404, 'not_found', 'Not found.')
    return found
  }
  const addFolder = (path: string) => {
    for (let part = path; part !== ''; part = parentOf(part)) if (!state.folders.includes(part)) state.folders.push(part)
    state.folders.sort()
  }

  return {
    'GET /api/projects/:team/starred/': () => ({ results: state.starred }),
    'POST /api/projects/:team/starred/': ({ body }) => {
      const item = { ...(body as unknown as Omit<StarredItem, 'id'>), id: state.nextId++ }
      state.starred = [...state.starred.filter((other) => !same(other, item)), item]
      return item
    },
    'PATCH /api/projects/:team/starred/': ({ body }) => {
      const order = body.order as number[]
      state.starred = state.starred.toSorted((a, b) => order.indexOf(a.id) - order.indexOf(b.id))
    },
    'DELETE /api/projects/:team/starred/:id/': ({ params }) => {
      state.starred = state.starred.filter(({ id }) => id !== Number(params.id))
    },
    'GET /api/projects/:team/recent/': () => ({ results: state.recent }),
    'POST /api/projects/:team/recent/': ({ body }) => {
      const item = { ...(body as unknown as RecentItem), viewed_at: new Date().toISOString() }
      state.recent = [item, ...state.recent.filter((other) => !same(other, item))]
    },

    'GET /api/projects/:team/folders/': () => ({ results: state.folders }),
    'POST /api/projects/:team/folders/': ({ body }) => {
      const path = String(body.path)
      if (state.folders.includes(path)) throw fail(400, 'invalid_input', 'This folder exists.', 'path')
      addFolder(path)
      return { path }
    },
    'PATCH /api/projects/:team/folders/': ({ body }) => {
      const [path, to] = [String(body.path), String(body.to)]
      const next = (old: string) => (isIn(old, path) ? to + old.slice(path.length) : old)
      state.folders = state.folders.map(next)
      addFolder(to)
      state.entries = state.entries.map((entry) => ({ ...entry, folder: next(entry.folder) }))
      return { path: to }
    },
    'POST /api/projects/:team/folders/delete/': ({ body }) => {
      const path = String(body.path)
      const folders = state.folders.filter((other) => isIn(other, path))
      const inside = state.entries.filter(({ folder }) => isIn(folder, path))
      const moved = inside.filter(({ shortcut }) => shortcut === null).map(({ type, ref, folder }) => ({ type, ref, from: folder }))
      const shortcuts = inside.filter(({ shortcut }) => shortcut !== null).map(({ type, ref, folder }) => ({ type, ref, folder }))
      state.folders = state.folders.filter((other) => !folders.includes(other))
      state.entries = state.entries
        .filter((entry) => !(entry.shortcut !== null && inside.includes(entry)))
        .map((entry) => (inside.includes(entry) ? { ...entry, folder: parentOf(path) } : entry))
      return { folders, moved, shortcuts }
    },
    'GET /api/projects/:team/folders/entries/': ({ query }) => {
      const folder = query.get('folder')
      const place = folder === '/' ? '' : folder
      const words = (query.get('search') ?? '').toLowerCase()
      const type = query.get('type')
      const found = state.entries.filter(
        (entry) =>
          (place === null || entry.folder === place) &&
          entry.name.toLowerCase().includes(words) &&
          (type === null || entry.type === type) &&
          (query.get('mine') !== 'true' || entry.created_by === world.user.id),
      )
      const isNewest = query.get('sort') === 'newest'
      found.sort((a, b) => (isNewest ? b.created_at.localeCompare(a.created_at) : a.name.localeCompare(b.name)))
      return { ...page(found), more: false }
    },
    'GET /api/projects/:team/folders/of/': ({ query }) => ({ folder: file({ type: query.get('type') ?? '', ref: query.get('ref') ?? '' }).folder }),
    'POST /api/projects/:team/folders/move/': ({ body }) => {
      const folder = String(body.folder)
      if (folder !== '') addFolder(folder)
      const moved = (body.items as Thing[]).map(({ type, ref }) => {
        const entry = file({ type, ref })
        const from = entry.folder
        entry.folder = folder
        return { type, ref, from }
      })
      return { moved }
    },
    'POST /api/projects/:team/folders/shortcuts/': ({ body }) => {
      const original = file({ type: String(body.type), ref: String(body.ref) })
      const id = state.nextId++
      state.entries.push({ ...original, folder: String(body.folder), shortcut: id })
      return { id }
    },
    'DELETE /api/projects/:team/folders/shortcuts/:id/': ({ params }) => {
      state.entries = state.entries.filter(({ shortcut }) => shortcut !== Number(params.id))
    },

    'GET /api/users/@me/invites/': () => state.invites,
    'POST /api/users/@me/invites/:invite/': ({ params }) => {
      const invite = state.invites.find(({ id }) => id === params.invite)
      const first = world.organizations[0]
      if (!invite || !first) throw fail(404, 'not_found', 'Not found.')
      const team = { ...first.teams[0]!, id: 50, project_id: 50, name: 'Default' }
      world.organizations.push({
        ...first,
        id: invite.organization_id,
        name: invite.organization_name,
        membership_level: LEVELS.member,
        teams: [team],
        projects: [{ id: 50, name: 'Bread', is_private: false, effective_membership_level: LEVELS.member, environments: [team] }],
      })
      world.organizationId = invite.organization_id
      world.teamId = team.id
      state.invites = state.invites.filter((other) => other !== invite)
      return { success: true }
    },
    'DELETE /api/users/@me/invites/:invite/': ({ params }) => {
      state.invites = state.invites.filter(({ id }) => id !== params.invite)
    },

    'GET /api/projects/:team/reminders/': () => ({ results: state.reminders }),
    'POST /api/projects/:team/reminders/': ({ body }) => {
      const made = { ...(body as unknown as Reminder), id: state.nextId++, created_at: new Date().toISOString() }
      state.reminders.push(made)
      return made
    },
    'PATCH /api/projects/:team/reminders/:id/': ({ params, body }) => {
      const found = state.reminders.find(({ id }) => id === Number(params.id))
      if (!found) throw fail(404, 'not_found', 'Not found.')
      return Object.assign(found, body)
    },
    'DELETE /api/projects/:team/reminders/:id/': ({ params }) => {
      state.reminders = state.reminders.filter(({ id }) => id !== Number(params.id))
    },

    'GET /api/projects/:team/members/': ({ params }) => ({ results: membersOf(params.team) }),
    'PUT /api/projects/:team/members/:user/': ({ params, body }) => {
      const members = membersOf(params.team)
      const known = members.find(({ user }) => user.uuid === params.user)
      const user = people.find(({ uuid }) => uuid === params.user)
      if (!user) throw fail(404, 'not_found', 'Not found.')
      if (known) known.is_admin = body.is_admin === true
      else members.push({ user, is_admin: body.is_admin === true })
    },
    'DELETE /api/projects/:team/members/:user/': ({ params }) => {
      state.members.set(Number(params.team), membersOf(params.team).filter(({ user }) => user.uuid !== params.user))
    },
  }
}
