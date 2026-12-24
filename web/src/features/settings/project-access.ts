import { LEVELS, type ProjectSummary } from '@/features/auth/api'

import type { Member } from './api'

export interface Listed {
  project_id: number
  user: string
  is_admin: boolean
}

export interface Access {
  project: ProjectSummary
  role: 'none' | 'member' | 'admin'
  /** Where it comes from. Only what was given for the project itself can be changed there. */
  source: 'organisation' | 'open' | 'listed' | 'none'
}

/** What a member can open, for every project that the viewer sees. */
export function accessOf(member: Pick<Member, 'level' | 'user'>, projects: readonly ProjectSummary[], listed: readonly Listed[]): Access[] {
  return projects.map((project): Access => {
    if (member.level >= LEVELS.admin) return { project, role: 'admin', source: 'organisation' }
    const own = listed.find((one) => one.project_id === project.id && one.user === member.user.uuid)
    if (own) return { project, role: own.is_admin ? 'admin' : 'member', source: 'listed' }
    return project.is_private ? { project, role: 'none', source: 'none' } : { project, role: 'member', source: 'open' }
  })
}

export const isOpen = ({ role }: Access) => role !== 'none'

/** A cell for a spreadsheet, in which no text of a person can become a formula. */
const cell = (value: string) => `"${(/^[=+\-@\t\r]/.test(value) ? `'${value}` : value).replaceAll('"', '""')}"`

export const toCsv = (rows: readonly (readonly string[])[]) => rows.map((row) => row.map(cell).join(',')).join('\r\n')
