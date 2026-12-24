import { Variable } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

/** The page belongs to `features/sql`. Its place is with the data, as in PostHog, and not beside the editor. */
export const nav: FeatureNav = {
  section: 'Data',
  order: 65,
  items: [
    {
      label: 'SQL variables',
      to: '/project/$teamId/data-management/variables',
      icon: Variable,
      keywords: 'hogql placeholders data management',
    },
  ],
}
