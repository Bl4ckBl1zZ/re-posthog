import { Activity, ListTree, Timer } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 10,
  items: [{ label: 'Activity', to: '/project/$teamId/activity/explore', icon: ListTree, covers: ['activity'], keywords: 'events explorer list' }],
  commands: [
    { label: 'Sessions', to: '/project/$teamId/activity/sessions', icon: Timer, keywords: 'visits activity' },
    { label: 'Live events', to: '/project/$teamId/activity/live', icon: Activity, keywords: 'stream realtime debug activity' },
  ],
}
