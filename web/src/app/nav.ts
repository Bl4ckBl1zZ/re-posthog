import type { RegisteredRouter } from '@tanstack/react-router'
import type { LucideIcon } from 'lucide-react'

type InProject = Extract<keyof RegisteredRouter['routesByPath'], `/project/$teamId/${string}`>
/** Pages of a project that need nothing but the project. Unknown addresses do not compile. */
export type ProjectPath = Exclude<InProject, `/project/$teamId/${string}$${string}` | `${string}/`>

export interface NavItem {
  label: string
  to: ProjectPath
  icon: LucideIcon
  /** Other words to find it by in the command palette. */
  keywords?: string
  /** Only for those who run the installation. */
  instanceAdmin?: boolean
}

/** The parts of the sidebar. `footer` is at the bottom, without a title. */
type Section = 'Analyse' | 'Data' | 'Release' | 'footer'

export interface FeatureNav {
  section: Section
  /** Low numbers come first. Leave gaps. */
  order: number
  /** Entries in the sidebar, which are in the command palette too. */
  items: NavItem[]
  /** Only in the command palette, such as "New insight". */
  commands?: NavItem[]
}

/** The `nav.ts` of every feature folder. */
const found = import.meta.glob<{ nav: FeatureNav }>('../features/*/nav.ts', { eager: true })
const ALL = Object.values(found)
  .map(({ nav }) => nav)
  .sort((a, b) => a.order - b.order)
const inSection = (section: Section) => ALL.filter((nav) => nav.section === section)

export const NAV_GROUPS = (['Analyse', 'Data', 'Release'] as const).map((label) => ({
  label,
  features: inSection(label),
}))

/** At the bottom of the sidebar. */
export const NAV_FOOTER = inSection('footer')
