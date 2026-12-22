import { Boxes } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  items: [{ label: 'Cohorts', to: '/project/$teamId/cohorts', icon: Boxes, keywords: 'segments groups of people' }],
}
