import { Bug, ChartNoAxesColumn, Settings2 } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Observe',
  order: 20,
  items: [
    {
      label: 'Error tracking',
      to: '/project/$teamId/error_tracking',
      icon: Bug,
      keywords: 'exceptions issues crashes stack trace source maps',
    },
  ],
  commands: [
    {
      label: 'Error tracking insights',
      to: '/project/$teamId/error_tracking/insights',
      icon: ChartNoAxesColumn,
      keywords: 'crash free sessions releases trends exceptions',
    },
    {
      label: 'Error tracking configuration',
      to: '/project/$teamId/error_tracking/configuration',
      icon: Settings2,
      keywords: 'alerts rules grouping assignment suppression spikes source maps symbol sets releases',
    },
  ],
}
