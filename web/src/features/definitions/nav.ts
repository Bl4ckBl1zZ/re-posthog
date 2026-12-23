import { Tags } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 60,
  items: [
    {
      label: 'Definitions',
      to: '/project/$teamId/data-management/events',
      icon: Tags,
      keywords: 'data management events properties taxonomy schema',
    },
  ],
}
