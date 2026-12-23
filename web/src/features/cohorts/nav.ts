import { Boxes, Plus } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 30,
  items: [{ label: 'Cohorts', to: '/project/$teamId/cohorts', icon: Boxes, keywords: 'segments groups of people' }],
  commands: [{ label: 'New cohort', to: '/project/$teamId/cohorts/new', icon: Plus }],
}
