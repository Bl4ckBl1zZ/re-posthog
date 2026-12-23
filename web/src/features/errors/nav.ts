import { Bug } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 50,
  items: [
    {
      label: 'Error tracking',
      to: '/project/$teamId/error_tracking',
      icon: Bug,
      keywords: 'exceptions issues crashes stack trace source maps',
    },
  ],
}
