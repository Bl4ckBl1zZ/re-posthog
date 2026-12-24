import type { ProjectSummary } from '@/features/auth/api'

export const NAME_TAKEN = 'Another project of the organisation has this name.'

/** Two projects with one name cannot be told apart. The server allows it, for those that have it already. */
export function isNameTaken(name: string, projects: readonly Pick<ProjectSummary, 'id' | 'name'>[], except?: number): boolean {
  const text = name.trim().toLowerCase()
  return text !== '' && projects.some((project) => project.id !== except && project.name.trim().toLowerCase() === text)
}
