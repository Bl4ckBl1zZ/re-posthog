import { Server } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'footer',
  order: 20,
  items: [
    {
      label: 'Instance',
      to: '/project/$teamId/instance',
      icon: Server,
      keywords: 'status jobs disk log lag version admin deleted projects bring back restore',
      instanceAdmin: true,
    },
  ],
}
