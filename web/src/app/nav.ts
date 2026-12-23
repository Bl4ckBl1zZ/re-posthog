import type { RegisteredRouter } from '@tanstack/react-router'
import type { LucideIcon } from 'lucide-react'

type InProject = Extract<keyof RegisteredRouter['routesByPath'], `/project/$teamId/${string}`>
/** Pages of a project that need nothing but the project. Unknown addresses do not compile. */
export type ProjectPath = Exclude<InProject, `/project/$teamId/${string}$${string}` | `${string}/`>

export interface NavItem {
  label: string
  to: ProjectPath
  icon: LucideIcon
  /** Beginnings of other addresses, after the project, on which this entry is marked too. */
  covers?: string[]
  /** Other words to find it by in the command palette. */
  keywords?: string
  /** Only for those who run the installation. */
  instanceAdmin?: boolean
}

/** The parts of the sidebar with a title, in order. Those without entries are not shown. */
const GROUPS = ['Analyse', 'Observe', 'Release', 'Data'] as const
/**
 * `Analyse` has the pages with charts, `Observe` what happened to single people and servers (replay,
 * errors, logs, AI), `Release` what changes for users, and `Data` what everything else is made of and
 * where it goes. `top` and `footer` have no title.
 */
type Section = (typeof GROUPS)[number] | 'top' | 'footer'

export interface FeatureNav {
  section: Section
  /** Low numbers come first. Leave gaps. */
  order: number
  /** Entries in the sidebar, which are in the command palette too. */
  items: NavItem[]
  /** Only in the command palette, such as "New insight". */
  commands?: NavItem[]
}

/** The `nav.ts` of every feature folder. A list is for a feature in two parts of the sidebar. */
const found = import.meta.glob<{ nav: FeatureNav | FeatureNav[] }>('../features/*/nav.ts', { eager: true })
const ALL = Object.values(found)
  .flatMap(({ nav }) => nav)
  .sort((a, b) => a.order - b.order)
const inSection = (section: Section) => ALL.filter((nav) => nav.section === section)

export const NAV_TOP = inSection('top')
export const NAV_GROUPS = GROUPS.map((label) => ({ label, features: inSection(label) })).filter(
  ({ features }) => features.some(({ items }) => items.length > 0),
)

/** At the bottom of the sidebar. */
export const NAV_FOOTER = inSection('footer')
