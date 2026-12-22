import type { RegisteredRouter } from '@tanstack/react-router'
import type { LucideIcon } from 'lucide-react'

import { nav as annotations } from '@/features/annotations/nav'
import { nav as cohorts } from '@/features/cohorts/nav'
import { nav as dashboards } from '@/features/dashboards/nav'
import { nav as events } from '@/features/events/nav'
import { nav as flags } from '@/features/flags/nav'
import { nav as insights } from '@/features/insights/nav'
import { nav as persons } from '@/features/persons/nav'
import { nav as replay } from '@/features/replay/nav'
import { nav as settings } from '@/features/settings/nav'
import { nav as sql } from '@/features/sql/nav'

type InProject = Extract<keyof RegisteredRouter['routesByPath'], `/project/$teamId/${string}`>
/** Pages of a project that need nothing but the project. Unknown addresses do not compile. */
export type ProjectPath = Exclude<InProject, `/project/$teamId/${string}$${string}` | `${string}/`>

export interface NavItem {
  label: string
  to: ProjectPath
  icon: LucideIcon
  /** Other words to find it by in the command palette. */
  keywords?: string
}

export interface FeatureNav {
  /** Entries in the sidebar, which are in the command palette too. */
  items: NavItem[]
  /** Only in the command palette, such as "New insight". */
  commands?: NavItem[]
}

export const NAV_GROUPS: { label: string; features: FeatureNav[] }[] = [
  { label: 'Analyse', features: [dashboards, insights, sql, annotations] },
  { label: 'Data', features: [events, persons, cohorts, replay] },
  { label: 'Release', features: [flags] },
]

/** At the bottom of the sidebar. */
export const NAV_FOOTER: FeatureNav[] = [settings]
