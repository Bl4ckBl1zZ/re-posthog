import { Tags, TriangleAlert } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 60,
  items: [
    {
      label: 'Definitions',
      to: '/project/$teamId/data-management/events',
      icon: Tags,
      covers: ['data-management/'],
      keywords: 'data management events properties taxonomy schema',
    },
  ],
  commands: [
    {
      label: 'Ingestion warnings',
      to: '/project/$teamId/data-management/ingestion-warnings',
      icon: TriangleAlert,
      keywords: 'data management problems lost dropped events merge',
    },
  ],
}
