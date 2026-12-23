import { CirclePlay } from 'lucide-react'

import type { FeatureNav } from '@/app/nav'

export const nav: FeatureNav = {
  section: 'Data',
  order: 40,
  items: [{ label: 'Session replay', to: '/project/$teamId/replay', icon: CirclePlay, keywords: 'recordings video' }],
}
