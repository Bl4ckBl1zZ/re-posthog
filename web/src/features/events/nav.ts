import { Activity } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 10,
  items: [
    { label: 'Live events', to: '/project/$teamId/activity/live', icon: Activity, keywords: 'stream realtime debug' },
  ],
}
