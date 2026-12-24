import { History, Plus, Tag, TriangleAlert, Zap } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 60,
  items: [
    {
      label: 'Event definitions',
      to: '/project/$teamId/data-management/events',
      icon: Zap,
      covers: ['data-management/events', 'data-management/history'],
      keywords: 'data management events taxonomy schema',
    },
    {
      label: 'Property definitions',
      to: '/project/$teamId/data-management/properties',
      icon: Tag,
      covers: ['data-management/properties'],
      keywords: 'data management properties taxonomy schema',
    },
    {
      label: 'Ingestion warnings',
      to: '/project/$teamId/data-management/ingestion-warnings',
      icon: TriangleAlert,
      covers: ['data-management/ingestion-warnings'],
      keywords: 'data management problems lost dropped events merge',
    },
  ],
  commands: [
    { label: 'New event definition', to: '/project/$teamId/data-management/events', icon: Plus, keywords: 'create event' },
    { label: 'History of definitions', to: '/project/$teamId/data-management/history', icon: History, keywords: 'data management activity log' },
  ],
}
